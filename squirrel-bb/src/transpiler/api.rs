//! The script API:
//! - `mod.transpile(script, function, transpiler)` on Modern Hooks' mod objects
//!   (`::Hooks.SQClass.Mod`): register `transpiler` (a function taking the `_code`
//!   object) for the function at path `function` in `script`. Throws when the script has
//!   already loaded (saying what loaded it), doesn't exist, or the path names no single
//!   function (listing what there is). The method is put on the class as soon as Modern
//!   Hooks makes it ([`offer_mod_method`], after each `include`), before any mod's
//!   preload file runs; without Modern Hooks there is none.
//! - `ModernEngine.Transpiler`, for writing transpilers, with or without Modern Hooks:
//!   - `listFunctions(script)`: every function in the script's code as
//!     `{ path, name, line, params }`, without running it; `printFunctions(script)` logs
//!     them; `disassemble(script, function)` gives that function's code as text;
//!   - `preview(script, function, transpiler)`: run `transpiler` on that function's
//!     code as `mod.transpile` would, loading nothing: `{ disassembly, skipped }` (the
//!     verified result, or `skipped` the reason it gave `_code.skip`); throws what
//!     would have been reported;
//!   - `Op`: the opcodes by name (`ModernEngine.Transpiler.Op.Load`).

use squirrel::bytecode::{self, Constant, FunctionEntry, FunctionPath, FunctionProto};
use squirrel::{SQVM, SqArray, SqRef, SqStrongRef, SqTable};

use super::Registration;
use crate::hash::normalize_path;
use crate::html_log::{self, Class};
use crate::source::{LoadedScript, ScriptSource};
use crate::state::SharedState;

/// The `ModernEngine.Transpiler.Op` table: each opcode's value by its name.
fn op_table(vm: &SQVM) -> SqStrongRef {
	let mut table = SqTable::new(vm);
	for op in squirrel::bytecode::Op::ALL {
		table.set(op.name(), *op as u8 as i64);
	}
	table.to_strong()
}

/// Build the `_code` class and `mod.transpile`, and give the `ModernEngine.Transpiler`
/// table.
pub(crate) fn install<S: ScriptSource + 'static>(vm: &mut SQVM, state: &SharedState<S>) -> SqStrongRef {
	let classes = super::code_object::build_classes(vm);
	let transpile = {
		let state = state.clone();
		vm.make_closure(move |vm: &SQVM, script: &str, function: &str, transpiler: SqStrongRef| -> Result<(), String> {
			// `this` is the mod object.
			let mod_id = vm
				.this_ref()
				.call_method_ret::<String, _>(vm, "getID", ())?
				.ok_or("transpile is a method of a Modern Hooks mod (`::Hooks.register(...)`)")?;
			add(vm, &state, &mod_id, script, function, transpiler)
		})
	};
	{
		let mut st = state.borrow_mut();
		st.transpilers.classes = Some(classes);
		st.transpilers.mod_method = Some(transpile);
	}
	let list = {
		let state = state.clone();
		vm.make_closure(move |vm: &SQVM, script: &str| -> Result<SqStrongRef, String> {
			let entries = bytecode::list_functions(&read_code(vm, &state, &normalize_path(script))?);
			Ok(entries_array(vm, &entries))
		})
	};
	let print = {
		let state = state.clone();
		vm.make_closure(move |vm: &SQVM, script: &str| -> Result<(), String> {
			let norm = normalize_path(script);
			let entries = bytecode::list_functions(&read_code(vm, &state, &norm)?);
			html_log::engine(Class::Info, "Transpiler", &listing(&norm, &entries));
			Ok(())
		})
	};
	let disassemble = {
		let state = state.clone();
		vm.make_closure(move |vm: &SQVM, script: &str, function: &str| -> Result<String, String> {
			let norm = normalize_path(script);
			let root = read_code(vm, &state, &norm)?;
			let path = FunctionPath::parse(function).map_err(|e| e.to_string())?;
			let code = squirrel::bytecode::Code::decode(path.resolve(&root).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
			Ok(super::code_object::disassemble(&code))
		})
	};
	let preview = {
		let state = state.clone();
		vm.make_closure(move |vm: &SQVM, script: &str, function: &str, transpiler: SqStrongRef| -> Result<SqStrongRef, String> {
			let norm = normalize_path(script);
			let root = read_code(vm, &state, &norm)?;
			let path = FunctionPath::parse(function).map_err(|e| e.to_string())?;
			let proto = path.resolve(&root).map_err(|e| e.to_string())?;
			let classes = state.borrow().transpilers.classes.clone().expect("installed");
			let mut out = SqTable::new(vm);
			match super::run_one(vm, &classes, &transpiler, &norm, function, proto, Vec::new())? {
				super::Outcome::Changed { edit, .. } => {
					out.set("disassembly", edit.disassemble(vm));
					out.set("skipped", SqRef::Null);
				}
				super::Outcome::Skipped(_, Some(threw)) => return Err(threw),
				super::Outcome::Skipped(reason, None) => {
					out.set("disassembly", super::code_object::disassemble(&squirrel::bytecode::Code::decode(proto).map_err(|e| e.to_string())?));
					out.set("skipped", reason);
				}
			}
			Ok(out.to_strong())
		})
	};
	let op = op_table(vm);
	let mut table = SqTable::new(vm);
	table.set("listFunctions", list);
	table.set("printFunctions", print);
	table.set("disassemble", disassemble);
	table.set("preview", preview);
	table.set("Op", op);
	table.to_strong()
}

/// Put `transpile` on Modern Hooks' mod class once it exists (see the module docs).
/// Called after each script `include` runs, until it has.
pub(crate) fn offer_mod_method<S: ScriptSource>(vm: &SQVM, state: &SharedState<S>) {
	let method = {
		let st = state.borrow();
		match (&st.transpilers.mod_method, st.transpilers.mod_method_installed) {
			(Some(method), false) => method.clone(),
			_ => return,
		}
	};
	let Some(SqRef::Table(hooks)) = SqTable::root(vm).get_ref("Hooks") else { return };
	let Some(SqRef::Table(classes)) = hooks.get_ref("SQClass") else { return };
	let Some(class) = classes.get_owned::<SqStrongRef>("Mod") else { return };
	if !matches!(class.get_value::<SqRef>(vm), Some(SqRef::Other(squirrel::SqObjectType::Class))) {
		return;
	}
	match class.new_slot(vm, "transpile", method) {
		Ok(()) => state.borrow_mut().transpilers.mod_method_installed = true,
		Err(e) => {
			html_log::engine(Class::Error, "Transpiler", &format!("can't add transpile to Modern Hooks' mods: {e}"));
			state.borrow_mut().transpilers.mod_method_installed = true;
		}
	}
}

fn add<S: ScriptSource>(vm: &SQVM, state: &SharedState<S>, mod_id: &str, script: &str, function: &str, transpiler: SqStrongRef) -> Result<(), String> {
	let norm = normalize_path(script);
	let what = format!("{mod_id}: transpile(\"{norm}\", \"{function}\")");
	if state.borrow().included.contains(&norm) {
		let how = state.borrow().transpilers.loaded_by.get(&norm).map_or_else(String::new, |by| by.describe());
		return Err(format!("{what}: \"{norm}\" has already loaded{how}"));
	}
	let path = FunctionPath::parse(function).map_err(|e| format!("{what}: {e}"))?;
	// Checked now, so a wrong path fails where the mod registers it, naming what there is.
	path.resolve(&read_code(vm, state, &norm).map_err(|e| format!("{what}: {e}"))?).map_err(|e| format!("{what}: {e}"))?;
	state.borrow_mut().transpilers.by_script.entry(norm).or_default().push(Registration {
		owner: super::Owner::Mod(mod_id.to_string()),
		function: path,
		transpiler,
	});
	Ok(())
}

/// The code of the script at `norm` as it would load (a mod's file over vanilla's),
/// without running it, as its transpilers see it: float literals rounded to single
/// precision. A source file is compiled without changing the VM: the constants its
/// `const` and `enum` declarations add are taken back out.
fn read_code<S: ScriptSource>(vm: &SQVM, state: &SharedState<S>, norm: &str) -> Result<FunctionProto, String> {
	let script = match crate::engine_scripts::load(norm) {
		Some(script) => script,
		None => state.borrow().source.load(norm).ok_or_else(|| format!("no script \"{norm}\""))?,
	};
	let bytes = match script {
		LoadedScript::Bytecode(bytes) => bytes,
		LoadedScript::Source(source) => {
			let consts = SqTable::consts(vm);
			let before = consts.shallow_clone();
			let compiled = vm.compile_capturing(&String::from_utf8_lossy(&source), &format!("{norm}.nut"));
			restore(&mut SqTable::consts(vm), &before);
			let closure = compiled.map_err(|e| format!("\"{norm}\" doesn't compile: {} (line {})", e.message, e.line))?;
			closure.write_closure(vm)?
		}
	};
	let mut root = bytecode::decode(&bytes).map_err(|e| format!("\"{norm}\": {e}"))?;
	round_floats(&mut root);
	Ok(root)
}

/// Round `proto`'s float literals, and its nested functions', to single precision, as
/// `set_f32_math` does to a script's closure when it loads.
fn round_floats(proto: &mut FunctionProto) {
	for literal in &mut proto.literals {
		if let Constant::Float(x) = literal {
			*x = f64::from(*x as f32);
		}
	}
	proto.functions.iter_mut().for_each(round_floats);
}

/// Make `table` hold exactly what `snapshot` does.
fn restore(table: &mut SqTable, snapshot: &SqTable) {
	for key in table.keys() {
		if !snapshot.contains(&key) {
			table.remove(&key);
		}
	}
	for (key, value) in snapshot.entries() {
		if let SqRef::String(key) = key {
			table.set(&key, value);
		}
	}
}

fn entries_array(vm: &SQVM, entries: &[FunctionEntry]) -> SqStrongRef {
	let mut array = SqArray::new(vm);
	for e in entries {
		let mut t = SqTable::new(vm);
		t.set("path", e.path.clone());
		match &e.name {
			Some(name) => t.set("name", name.clone()),
			None => t.set("name", SqRef::Null),
		}
		t.set("line", e.line);
		let mut params = SqArray::new(vm);
		for p in &e.params {
			params.push(p.clone());
		}
		t.set("params", params);
		array.push(t);
	}
	array.to_strong()
}

/// `printFunctions`' text: one line per function, indented by depth.
fn listing(norm: &str, entries: &[FunctionEntry]) -> String {
	let mut out = format!("Functions in \"{norm}\":");
	for e in entries {
		let depth = e.path.matches('.').count();
		out.push_str(&format!("\n{}{}  (line {}; {})", "  ".repeat(depth + 1), e.path, e.line, e.params.join(", ")));
	}
	out
}
