//! Transpiler hooks (`mod.transpile`, `ModernEngine.Transpiler`): a mod names a function in a script
//! and a transpiler, a script function that rewrites that function's code before the
//! script loads. For mod authors: `docs/modding.md`, "Transpiler hooks".
//!
//! - [`api`]: the script API (`mod.transpile`; `listFunctions`, `printFunctions`,
//!   `disassemble`, `preview` and `Op` in `ModernEngine.Transpiler`).
//! - [`code_object`]: the `_code` object a transpiler gets, and its matchers.
//! - [`edit`]: what that object edits, and instructions as tables.
//! - [`report`]: how a failed transpiler is reported.
//!
//! A target is a script path and a function path (`squirrel::bytecode::path`), two
//! arguments. When the script loads ([`patch`], from `include`), its code is decoded,
//! each transpiler registered for it runs in registration order on the code of its
//! function, and the result is loaded in place of the original. Every closure made
//! from a patched function (every `inherit`/`new` level, every wrapper a hook framework
//! puts around it) runs the patched code: there is no wrapper and no cost per call.
//!
//! A script that has already loaded can't be a target: `transpile` throws. A transpiler
//! that fails (it throws, or the verifier rejects its output: `squirrel::bytecode::verify`)
//! is reported to the player ([`report`]) and its function stays as the transpilers
//! before it left it. One that skips (`_code.skip(reason)`: the code isn't what it was
//! written for, say the game fixed the bug itself) leaves it the same way, logged as a
//! warning only.

mod api;
mod code_object;
mod edit;
mod report;
#[cfg(test)]
mod tests;

use std::collections::HashMap;

use squirrel::bytecode::{self, Code, FunctionPath, FunctionProto};
use squirrel::{SQVM, SqStrongRef};

pub(crate) use api::{install, offer_mod_method};
use code_object::Classes;
use edit::Edit;

use crate::html_log::{self, Class};

/// Whose a transpiler is.
#[derive(Clone, Debug)]
pub(crate) enum Owner {
	/// A mod's (`mod.transpile`): a failure is an error the player is shown.
	Mod(String),
	/// One of the engine's vanilla fixes (`crate::vanilla_fixes`), by id: every outcome is
	/// logged and recorded, and a failure is a warning only (the game goes on with the
	/// function as it was).
	Fix(String),
}

impl Owner {
	/// What the log calls it.
	fn label(&self) -> String {
		match self {
			Owner::Mod(id) => format!("Mod {id}"),
			Owner::Fix(id) => format!("Vanilla fix {id}"),
		}
	}
}

/// One registered transpiler: a `mod.transpile`, or a vanilla fix.
pub(crate) struct Registration {
	pub(crate) owner: Owner,
	pub(crate) function: FunctionPath,
	pub(crate) transpiler: SqStrongRef,
}

/// The transpilers registered for scripts not yet loaded, the classes of `_code` and
/// its matchers, and what loaded each script (for "too late" errors).
#[derive(Default)]
pub(crate) struct Transpilers {
	by_script: HashMap<String, Vec<Registration>>,
	classes: Option<Classes>,
	/// `transpile`, for Modern Hooks' mod class once it exists.
	mod_method: Option<SqStrongRef>,
	mod_method_installed: bool,
	/// Every script loaded so far, and what loaded it.
	loaded_by: HashMap<String, LoadedBy>,
	/// Whether a mod's preload file (`scripts/!mods_preload/`) has started.
	mods_started: bool,
	/// Every failure reported so far, as reported.
	pub(crate) errors: Vec<String>,
	/// Every skip (`_code.skip`) logged so far, as logged.
	pub(crate) skips: Vec<String>,
	/// What each vanilla fix did, by id, in the order their scripts loaded.
	pub(crate) fixes: Vec<(String, crate::vanilla_fixes::FixOutcome)>,
}

/// What loaded a script.
pub(crate) struct LoadedBy {
	/// The script code that included it or made one of its classes: `source:line`.
	caller: Option<String>,
	/// Before any mod's preload file ran (preload.nut, `scripts/config/`, `scripts/dlc/`).
	before_mods: bool,
	/// While Modern Hooks ran its queue (from `scripts/!mods_preload/~~modern_hooks`).
	during_queue: bool,
}

/// The preload file that runs Modern Hooks' queue.
const MODERN_HOOKS_QUEUE: &str = "scripts/!mods_preload/~~modern_hooks";

impl LoadedBy {
	/// The error's explanation: `" (by …); …"`.
	fn describe(&self) -> String {
		let by = self.caller.as_ref().map_or_else(String::new, |c| format!(" (by {c})"));
		if self.before_mods {
			format!("{by}, before any mod's code runs, so no mod can change it")
		} else if self.during_queue {
			format!("{by} during Modern Hooks' queue; call mod.transpile in a queue function of ::Hooks.QueueBucket.First")
		} else {
			format!("{by}; call mod.transpile before it loads, in a queue function of ::Hooks.QueueBucket.First")
		}
	}
}

impl Transpilers {
	/// Whether any transpiler targets `script`.
	pub(crate) fn targets(&self, script: &str) -> bool {
		self.by_script.contains_key(script)
	}

	/// How many scripts' loaders are recorded, and roughly their bytes, for the memory report.
	pub(crate) fn loads_recorded(&self) -> usize {
		self.loaded_by.len()
	}

	pub(crate) fn loads_bytes(&self) -> usize {
		crate::memory_report::map_bytes(&self.loaded_by)
			+ self.loaded_by.iter().map(|(k, v)| k.capacity() + v.caller.as_ref().map_or(0, String::capacity)).sum::<usize>()
	}

	/// `script` is loading, called by `caller`, with `load_stack` the scripts loading.
	pub(crate) fn note_load(&mut self, script: &str, caller: Option<squirrel::Frame>, load_stack: &[String]) {
		if script.starts_with("scripts/!mods_preload/") {
			self.mods_started = true;
		}
		let caller = caller.and_then(|f| f.source.map(|s| format!("{s}:{}", f.line)));
		let during_queue = load_stack.iter().any(|p| p == MODERN_HOOKS_QUEUE);
		self.loaded_by.insert(script.to_string(), LoadedBy { caller, before_mods: !self.mods_started, during_queue });
	}
}

/// Register the engine's vanilla fix `owner` for `function` in `script` (before any
/// script loads, ahead of every mod's). A path that doesn't parse is logged; one that
/// names no function in the script is found when it loads, and reported as the fix's
/// failure then (a warning).
pub(crate) fn register_fix<S: crate::source::ScriptSource>(
	state: &crate::state::SharedState<S>,
	owner: Owner,
	script: &str,
	function: &str,
	transpiler: SqStrongRef,
) {
	match FunctionPath::parse(function) {
		Ok(path) => {
			let norm = crate::hash::normalize_path(script);
			state.borrow_mut().transpilers.by_script.entry(norm).or_default().push(Registration { owner, function: path, transpiler });
		}
		Err(e) => html_log::engine(Class::Error, "Transpiler", &format!("{}: {function}: {e}", owner.label())),
	}
}

/// Literals that are objects, by the function they're in (its indices from the
/// script's top level) and their index.
type Objects = HashMap<Vec<usize>, Vec<(usize, SqStrongRef)>>;

/// What `include` does with a script's closure when transpilers target it: the
/// closure its patched code makes. Failures are reported, never raised: the script
/// loads, with whatever patches succeeded.
pub(crate) fn patch<S: crate::source::ScriptSource>(
	vm: &SQVM,
	state: &crate::state::SharedState<S>,
	script: &str,
	closure: SqStrongRef,
) -> SqStrongRef {
	let (registrations, classes) = {
		let mut st = state.borrow_mut();
		let registrations = st.transpilers.by_script.remove(script).unwrap_or_default();
		(registrations, st.transpilers.classes.clone())
	};
	let Some(classes) = classes else {
		return closure;
	};
	let fail = |owner: &Owner, function: &str, message: &str| {
		let text = report::failure(&owner.label(), script, function, message);
		match owner {
			Owner::Mod(_) => {
				report::show(vm, &text);
				state.borrow_mut().transpilers.errors.push(text);
			}
			Owner::Fix(id) => {
				html_log::engine(Class::Warning, "Transpiler", &text);
				let outcome = crate::vanilla_fixes::FixOutcome::Failed(message.to_string());
				state.borrow_mut().transpilers.fixes.push((id.clone(), outcome));
			}
		}
	};
	let original = match closure.write_closure(vm).and_then(|bytes| bytecode::decode(&bytes).map_err(|e| e.to_string())) {
		Ok(root) => root,
		Err(e) => {
			for r in &registrations {
				fail(&r.owner, &r.function.to_string(), &format!("the script's code can't be read: {e}"));
			}
			return closure;
		}
	};
	let mut root = original.clone();
	let mut objects = Objects::new();
	// Who changed which function, in order: their changes stand only if the script loads.
	let mut changed: Vec<(Owner, String)> = Vec::new();
	for r in registrations {
		let function = r.function.to_string();
		let indices = match r.function.indices(&root) {
			Ok(indices) => indices,
			Err(e) => {
				fail(&r.owner, &function, &e.to_string());
				continue;
			}
		};
		let held = objects.get(&indices).cloned().unwrap_or_default();
		match run_one(vm, &classes, &r.transpiler, script, &function, at(&root, &indices), held) {
			Ok(Outcome::Changed { proto, edit }) => {
				*at_mut(&mut root, &indices) = proto;
				objects.insert(indices, edit.objects);
				changed.push((r.owner.clone(), function));
			}
			Ok(Outcome::Skipped(reason, threw)) => {
				let text = report::skipped(&r.owner.label(), script, &function, &reason);
				html_log::engine(Class::Warning, "Transpiler", &text);
				{
					let mut st = state.borrow_mut();
					if let Owner::Fix(id) = &r.owner {
						st.transpilers.fixes.push((id.clone(), crate::vanilla_fixes::FixOutcome::of_skip(&reason)));
					}
					st.transpilers.skips.push(text);
				}
				if let Some(message) = threw {
					fail(&r.owner, &function, &message);
				}
			}
			Err(message) => fail(&r.owner, &function, &message),
		}
	}
	if root == original && objects.values().all(Vec::is_empty) {
		return closure;
	}
	let patched = load(vm, &root).map_err(|e| format!("the patched script doesn't load: {e}")).and_then(|patched| {
		for (indices, held) in &objects {
			for (literal, value) in held {
				patched
					.set_function_literal(vm, indices, *literal, value)
					.map_err(|e| format!("a literal of the patched script can't be set: {e}"))?;
			}
		}
		Ok(patched)
	});
	match patched {
		Ok(patched) => {
			for (owner, function) in &changed {
				if let Owner::Fix(id) = owner {
					html_log::engine(Class::Info, "Transpiler", &report::applied(id, script, function));
					state.borrow_mut().transpilers.fixes.push((id.clone(), crate::vanilla_fixes::FixOutcome::Applied));
				}
			}
			patched
		}
		Err(message) => {
			whole_script_failed(vm, state, script, &changed, &message);
			closure
		}
	}
}

/// The script, patched by `changed` (who changed which function), doesn't load, so it
/// loads as it was and none of their changes apply. Each fix among them failed (a
/// warning); when mods are among them, it is an error the player is shown, theirs.
fn whole_script_failed<S: crate::source::ScriptSource>(
	vm: &SQVM,
	state: &crate::state::SharedState<S>,
	script: &str,
	changed: &[(Owner, String)],
	message: &str,
) {
	let mut who: Vec<String> = Vec::new();
	for (owner, _) in changed {
		if !who.contains(&owner.label()) {
			who.push(owner.label());
		}
	}
	let message = format!("{message} (changed by {})", who.join(", "));
	for (owner, function) in changed {
		if let Owner::Fix(id) = owner {
			html_log::engine(Class::Warning, "Transpiler", &report::failure(&owner.label(), script, function, &message));
			state.borrow_mut().transpilers.fixes.push((id.clone(), crate::vanilla_fixes::FixOutcome::Failed(message.clone())));
		}
	}
	let mods: Vec<&str> = who.iter().map(String::as_str).filter(|w| w.starts_with("Mod ")).collect();
	if !mods.is_empty() {
		let text = report::script_failed(&mods.join(", "), script, &message);
		report::show(vm, &text);
		state.borrow_mut().transpilers.errors.push(text);
	}
}

/// Load a script's patched code.
fn load(vm: &SQVM, root: &FunctionProto) -> Result<SqStrongRef, String> {
	#[cfg(test)]
	if FAIL_LOAD.get() {
		return Err("a load failure made by a test".to_string());
	}
	vm.load_closure(&bytecode::encode(root))
}

#[cfg(test)]
thread_local! {
	/// Whether patched code fails to load ([`load`]), for the tests of how that's reported.
	static FAIL_LOAD: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// What a transpiler did with its function.
pub(crate) enum Outcome {
	/// Changed it (or left it as it was without skipping): the code to load, verified,
	/// and the edit it came from (its object literals, its disassembly).
	Changed { proto: FunctionProto, edit: Edit },
	/// Skipped it (`_code.skip(reason)`): the function stays as it was. The second is
	/// what it threw after skipping, an error all the same.
	Skipped(String, Option<String>),
}

/// Run `transpiler` on `function`'s code (`proto`, whose object literals are `objects`).
pub(crate) fn run_one(
	vm: &SQVM,
	classes: &Classes,
	transpiler: &SqStrongRef,
	script: &str,
	function: &str,
	proto: &FunctionProto,
	objects: Vec<(usize, SqStrongRef)>,
) -> Result<Outcome, String> {
	let code = Code::decode(proto).map_err(|e| format!("its code can't be read: {e}"))?;
	let (object, shared) = classes.code_object(vm, Edit::new(code, objects), script, function);
	let result = transpiler.call(vm, (object,));
	// The object is spent either way: a transpiler that kept it can't change code that
	// has already loaded.
	let edit = shared.borrow_mut().take();
	let edit = edit.ok_or("the transpiler's code object was lost")?;
	if let Some(reason) = edit.skipped {
		// A skip stands even when the transpiler threw after it: it said why. The throw
		// is still a bug in it.
		return Ok(Outcome::Skipped(reason, result.err().map(|e| format!("the transpiler threw after skipping it: {e}"))));
	}
	result.map_err(|e| format!("the transpiler threw: {e}"))?;
	let patched = edit.code.encode().map_err(|e| format!("its code is broken: {e}"))?;
	bytecode::verify(&patched).map_err(|e| {
		let line = e.instruction.map(|i| format!(" (`{}`)", edit.instruction_text(vm, i))).unwrap_or_default();
		format!("the code it made is unsafe to run, so it was rejected: {e}{line}")
	})?;
	Ok(Outcome::Changed { proto: patched, edit })
}

fn at<'a>(root: &'a FunctionProto, indices: &[usize]) -> &'a FunctionProto {
	indices.iter().fold(root, |f, &i| &f.functions[i])
}

fn at_mut<'a>(root: &'a mut FunctionProto, indices: &[usize]) -> &'a mut FunctionProto {
	indices.iter().fold(root, |f, &i| &mut f.functions[i])
}
