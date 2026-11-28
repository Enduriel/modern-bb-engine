//! The [`ModuleSystem`]: the public handle, the `include` loader, and installing
//! the native `include` / `inherit` / `new` / `isKindOf` functions plus the `IO`
//! table (see `io_table`) into a VM.

use std::cell::RefCell;
use std::rc::Rc;

use squirrel::{Retained, SQVM, SqStrongRef, SqTable, StackArgs, This};

use crate::class::{adopt_base, inherit, is_kind_of, new_instance, prototype};
use crate::compile_context::compile_context;
use crate::error::ScriptError;
use crate::hash::normalize_path;
use crate::source::{LoadedScript, ScriptSource};
use crate::state::{SharedState, State};

/// Load, compile and run the script at `path` exactly once.
///
/// The path is marked loaded (and pushed as the current load path) *before* the
/// script runs, so a class script's top-level `inherit` sees its own path and a
/// circular include cannot loop. No state borrow is held while the script runs,
/// since it re-enters the module system.
pub(crate) fn include<S: ScriptSource>(
	vm: &SQVM,
	state: &SharedState<S>,
	path: &str,
) -> Result<(), ScriptError> {
	let norm = normalize_path(path);

	if state.borrow().included.contains(&norm) {
		return Ok(());
	}

	// The engine's own scripts aren't the source's to cache.
	let ours = crate::engine_scripts::load(&norm);
	let caches_compiles = ours.is_none() && state.borrow().source.caches_compiles();
	let script = match ours {
		Some(script) => script,
		None => state
			.borrow()
			.source
			.load_for(&norm, &|| compile_context(vm))
			.ok_or_else(|| match state.borrow().source.load_failure(&norm) {
				Some(failure) => ScriptError::Unreadable { file: failure.file, reason: failure.reason },
				None => ScriptError::NotFound(norm.clone()),
			})?,
	};

	let caller = vm.calling_script();
	{
		let mut st = state.borrow_mut();
		st.included.insert(norm.clone());
		let st = &mut *st;
		st.transpilers.note_load(&norm, caller, &st.load_stack);
		st.load_stack.push(norm.clone());
	}

	// Source is compiled, bytecode loaded; either way the closure runs in a scope of
	// its own: a fresh, empty table without a delegate as `this` (probed: so a file's
	// `this.X <- …` and file-scope functions stay in it, and `skills/actives/split.nut`
	// doesn't replace the stdlib `split`). Reads like `this.Const` still find the
	// globals through the VM's root fallback, and vanilla makes its globals through
	// `getroottable()`. Hook frameworks find a file's class in its scope (Modern Hooks
	// reads the file's `this` when its `main` returns). Game (and mod) scripts compute
	// floats in single precision like the original 32-bit-float engine, required for
	// seed-exact worldgen (see `SqStrongRef::set_f32_math`). No state borrow is held
	// across the run.
	let closure = match script {
		LoadedScript::Source(bytes) => {
			let before = caches_compiles.then(|| compile_context(vm));
			// Named like the original names a source file: its path with `.nut` (hook
			// frameworks read it back from the stack and cut the extension off).
			let compiled = vm.compile(&String::from_utf8_lossy(&bytes), &format!("{norm}.nut"));
			// Offer the compile for caching, unless it declared constants: loading it
			// from a cache would skip those declarations, which later compiles rely on.
			if let (Ok(closure), Some(before)) = (&compiled, before)
				&& compile_context(vm) == before
				&& let Ok(bytecode) = closure.write_closure(vm)
			{
				state.borrow().source.compiled(&norm, before, &bytecode);
			}
			compiled
		}
		// SAFETY: a source's bytecode is the transcode of a `.cnut` file or this VM's own
		// compile kept by the script cache (keyed and checksummed). The game's own `.cnut`
		// files are its compiler's output. A mod's is only said to be: a hand-made or
		// corrupt one breaks `load_closure_unchecked`'s contract and can corrupt memory,
		// as it can in the original, which loads it unchecked too. That is accepted for
		// parity: verifying would cost several times the load (some 360 ms over the
		// game's 3,100 scripts against 80).
		LoadedScript::Bytecode(bytes) => unsafe { vm.load_closure_unchecked(&bytes) },
	};
	// Transpilers registered for this script patch its code now, before it runs. They
	// see its float literals rounded to single precision, as the mods' own scripts
	// write theirs: a source's `0.1` matches a mod's `0.1` as a `.cnut` file's does. The
	// patched closure is a new one, which computes in single precision too.
	let closure = closure.map(|closure| {
		closure.set_f32_math(vm, true);
		if state.borrow().transpilers.targets(&norm) {
			let patched = crate::transpiler::patch(vm, state, &norm, closure);
			patched.set_f32_math(vm, true);
			patched
		} else {
			closure
		}
	});
	let scope = SqTable::new(vm).to_strong();
	state.borrow_mut().scopes.insert(norm.clone(), scope.clone());
	let result = closure.and_then(|closure| closure.call_with_this(vm, &scope, ()));

	state.borrow_mut().load_stack.pop();
	// Modern Hooks' mod class gets `mod.transpile` as soon as a script made it.
	crate::transpiler::offer_mod_method(vm, state);
	result.map_err(ScriptError::Runtime)?;
	// A base class is stamped as soon as its script has run (see `adopt_base`).
	adopt_base(vm, state, &norm);
	Ok(())
}

/// A `ScriptSource`-erased "instantiate a class by path" callback (the `this.new`
/// semantics), so a subsystem can construct script objects without naming the
/// concrete [`ScriptSource`] type — e.g. the state stack creating its states. Get
/// one from [`ModuleSystem::instantiator`]; it shares the same prototype cache.
pub type Instantiator = Rc<dyn Fn(&SQVM, &str) -> Result<SqStrongRef, String>>;

/// Reads a non-script game file through the [`ScriptSource`] (see
/// [`ScriptSource::read_file`]).
pub type FileReader = Rc<dyn Fn(&str) -> Option<Vec<u8>>>;

/// The Battle Brothers module / class system for a VM.
///
/// Construct one with a [`ScriptSource`], [`install`](Self::install) its native
/// functions into the VM (before any game script runs), then drive loading with
/// [`include`](Self::include) / [`instantiate`](Self::instantiate). Game scripts
/// use `this.include` / `this.inherit` / `this.new` / `isKindOf` directly.
///
/// The state is shared (an `Rc<RefCell<…>>`) with the installed closures, so the
/// `ModuleSystem` handle and the VM's native functions operate on the same cache.
///
/// # Drop order
/// The prototype cache holds [`SqStrongRef`]s, which release against the VM on
/// drop, so a `ModuleSystem` must be dropped **before** its VM is closed (the host
/// owns the VM at the top and drops the service first, which satisfies this).
pub struct ModuleSystem<S: ScriptSource> {
	state: SharedState<S>,
}

impl<S: ScriptSource> crate::memory_report::ReportMemory for ModuleSystem<S> {
	fn report_memory(&self, report: &mut crate::memory_report::MemoryReport) {
		use crate::memory_report::{map_bytes, set_bytes};
		let st = self.state.borrow();
		let keys = |m: &std::collections::HashMap<String, SqStrongRef>| m.keys().map(String::capacity).sum::<usize>();
		report.add("module system", "class prototypes", st.prototypes.len(), map_bytes(&st.prototypes) + keys(&st.prototypes));
		report.add("module system", "script scopes", st.scopes.len(), map_bytes(&st.scopes) + keys(&st.scopes));
		report.add("module system", "scripts included", st.included.len(), set_bytes(&st.included));
		report.add("module system", "class parents", st.parents.len(), map_bytes(&st.parents));
		report.add("module system", "class name hashes", st.by_hash.len(), map_bytes(&st.by_hash));
		report.add("module system", "instance counts", st.instance_counts.len(), map_bytes(&st.instance_counts));
		report.add("module system", "scripts' loaders (transpilers)", st.transpilers.loads_recorded(), st.transpilers.loads_bytes());
	}
}

impl<S: ScriptSource + 'static> ModuleSystem<S> {
	/// Create a module system backed by `source` for resolving script paths.
	pub fn new(source: S) -> Self {
		ModuleSystem {
			state: Rc::new(RefCell::new(State::new(source))),
		}
	}

	/// Build class levels as lazy clones (the default) or as plain ones (see `class.rs`,
	/// "Lazy levels"): the scripts see the same either way, which the tests compare.
	/// Set it before any class loads.
	pub fn set_lazy_levels(&self, lazy: bool) {
		self.state.borrow_mut().lazy_levels = lazy;
	}

	/// Whether new instances' member tables `m` are lazy deep copies (the default; see
	/// `class.rs`), or plain ones.
	pub fn set_lazy_members(&self, lazy: bool) {
		self.state.borrow_mut().lazy_members = lazy;
	}

	/// Install the native module-system functions into `vm`'s root table:
	/// `include`, `inherit`, `new`, `isKindOf`, and the `IO` hash registry
	/// (`scriptFilenameByHash` / `scriptHashByFilename`). Call once, before any
	/// game script runs.
	pub fn install(&self, vm: &mut SQVM) {
		// The VM's lookup cache (global reads and inherited methods through the class
		// levels), on unless `BB_LOOKUP_CACHE=0` (to compare without it).
		if std::env::var("BB_LOOKUP_CACHE").is_ok_and(|v| v == "0") {
			vm.set_lookup_cache(false);
		}
		{
			let state = self.state.clone();
			vm.register("include", move |vm: &SQVM, path: &str| {
				crate::missing_script::include_or_skip(vm, include(vm, &state, path))
			});
		}
		{
			let state = self.state.clone();
			vm.register("inherit", move |vm: &SQVM, parent: &str, body: SqTable| {
				crate::missing_script::inherit_or_null(vm, parent, inherit(vm, &state, parent, body))
			});
		}
		{
			let state = self.state.clone();
			vm.register("new", move |vm: &SQVM, path: &str| {
				crate::missing_script::new_or_null(vm, path, new_instance(vm, &state, path))
			});
		}
		{
			// The original puts two natives on every instance's base level, bound to the
			// instance. Calling them crashes the original (probed 2026-10-14: `base()`, and
			// `typeof` of what `self()` returns); here `self()` is the instance and
			// `base()` its first super level.
			let self_native = vm.make_closure(|vm: &SQVM, this: This, _args: StackArgs| this.to_strong(vm));
			let base_native = vm.make_closure(|vm: &SQVM, this: This, _args: StackArgs| -> Option<SqStrongRef> {
				let me = this.to_strong(vm);
				let table = me.as_table(vm)?;
				table.delegate().map(|t| t.to_strong())
			});
			let natives = crate::native::inject::Natives::new(vec![("self", self_native), ("base", base_native)]);
			self.state.borrow_mut().class_natives = Some(std::rc::Rc::new(natives));
		}
		{
			let state = self.state.clone();
			// `isKindOf` must accept ANY value for the object (BB calls e.g.
			// `isKindOf("trait.oath_of_honor", "skill")` with a plain string and
			// expects `false`, not a type error). Take it as a `Retained` (typemask
			// `.`), and only walk the chain when it is actually a table/instance.
			vm.register("isKindOf", move |vm: &SQVM, obj: Retained, name: &str| {
				obj.0
					.as_table(vm)
					.is_some_and(|t| is_kind_of(&state, t, name))
			});
		}
		crate::io_table::install(vm, &self.state);
		crate::modern_engine::install(vm, &self.state);
	}

	/// The fonts mods registered, from the `from`th on (0-based), in registration order.
	pub fn font_registrations(&self, from: usize) -> Vec<std::rc::Rc<crate::modern_engine::FontRegistration>> {
		self.state.borrow().fonts.get(from..).unwrap_or_default().to_vec()
	}

	/// Every transpiler failure reported so far (`ModernEngine.Transpiler`), as reported.
	pub fn transpiler_errors(&self) -> Vec<String> {
		self.state.borrow().transpilers.errors.clone()
	}

	/// Every transpiler skip (`_code.skip`) logged so far, as logged.
	pub fn transpiler_skips(&self) -> Vec<String> {
		self.state.borrow().transpilers.skips.clone()
	}

	/// Register the engine's vanilla fixes `fixes` asks for (`crate::vanilla_fixes`).
	/// Call after [`install`](Self::install), before any game script runs.
	pub fn register_vanilla_fixes(&self, vm: &SQVM, fixes: &crate::VanillaFixes) {
		crate::vanilla_fixes::register(vm, &self.state, fixes);
	}

	/// What each vanilla fix did so far, by id, in the order their scripts loaded.
	pub fn vanilla_fixes(&self) -> Vec<(String, crate::FixOutcome)> {
		self.state.borrow().transpilers.fixes.clone()
	}

	/// Load, compile and run the script at `path` (once). Host entry point for the
	/// `this.include` semantics — e.g. running `preload`.
	///
	/// Drive the boot through this (`include("scripts/preload")`), not a bare
	/// `run_script`: `preload`'s final `enumerateFiles("scripts/")` sweep lists
	/// `scripts/preload` itself, and only the run-once guard (which marks a path
	/// loaded *before* running it) makes that self-include a harmless no-op rather
	/// than unbounded recursion.
	pub fn include(&self, vm: &SQVM, path: &str) -> Result<(), ScriptError> {
		include(vm, &self.state, path)
	}

	/// Instantiate the class at `path` (the `this.new` semantics), returning the
	/// constructed object as an owned strong reference for the host to keep.
	pub fn instantiate(&self, vm: &SQVM, path: &str) -> Result<SqStrongRef, ScriptError> {
		new_instance(vm, &self.state, path)
	}

	/// A clonable, `ScriptSource`-erased [`Instantiator`] sharing this system's
	/// prototype cache — for subsystems (e.g. the state stack) that construct script
	/// objects but must not be generic over the source type.
	pub fn instantiator(&self) -> Instantiator {
		let state = self.state.clone();
		Rc::new(move |vm: &SQVM, path: &str| {
			new_instance(vm, &state, path).map_err(|e| e.to_string())
		})
	}

	/// A handle that reads non-script game files from the source.
	pub fn file_reader(&self) -> FileReader {
		let state = self.state.clone();
		Rc::new(move |path: &str| state.borrow().source.read_file(path))
	}

	/// Resolve (loading if needed) the class prototype for `path` as an owned
	/// strong reference.
	pub fn prototype(&self, vm: &SQVM, path: &str) -> Result<SqStrongRef, ScriptError> {
		Ok(prototype(vm, &self.state, path)?.to_strong())
	}

	/// Whether the script at `path` has already been loaded.
	pub fn is_loaded(&self, path: &str) -> bool {
		self.state.borrow().included.contains(&normalize_path(path))
	}
}

impl<S: ScriptSource> ModuleSystem<S> {
	/// Release the prototype cache (its [`SqStrongRef`]s). **Call this before the VM
	/// is closed.**
	///
	/// Dropping the `ModuleSystem` handle is NOT enough: the native `include`/
	/// `inherit`/`new` closures (and any subsystem holding the
	/// [`instantiator`](Self::instantiator), e.g. the state stack) capture the shared
	/// `State`, so it — and the prototype `SqStrongRef`s it holds — stays alive until
	/// those VM closures are freed *during* `sq_close`. Refs dropped at that point
	/// release nothing (the VM is mid-teardown; see `squirrel`'s `vm::closing`), so
	/// the prototypes would only go when `sq_close` frees everything. Clearing here,
	/// while the VM is fully alive, releases them safely; the later (empty) `State`
	/// drop during `sq_close` is then a no-op. (Not bound by `'static` so [`Drop`]
	/// impls — e.g. [`Engine`](crate::Engine) — can call it.)
	pub fn clear(&self) {
		let mut st = self.state.borrow_mut();
		st.prototypes.clear();
		st.parents.clear();
		st.by_hash.clear();
		st.included.clear();
		st.scopes.clear();
		st.class_natives = None;
		st.transpilers = Default::default();
	}
}
