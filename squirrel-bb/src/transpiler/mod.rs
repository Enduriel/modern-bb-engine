//! Transpiler hooks (`ModernEngine.Transpiler`): a mod names a function in a script
//! and a transpiler, a script function that rewrites that function's code before the
//! script loads. For mod authors: `docs/modding.md`, "Transpiler hooks".
//!
//! - [`api`]: the script API (`add`, `listFunctions`, `printFunctions`).
//! - [`code_object`]: the `_code` object a transpiler gets.
//! - [`report`]: how a failed transpiler is reported.
//!
//! A target is a script path and a function path (`squirrel::bytecode::path`), two
//! arguments. When the script loads ([`patch`], from `include`), its code is decoded,
//! each transpiler registered for it runs in registration order on the code of its
//! function, and the result is loaded in place of the original. Every closure made
//! from a patched function (every `inherit`/`new` level, every wrapper a hook framework
//! puts around it) runs the patched code: there is no wrapper and no cost per call.
//!
//! A script that has already loaded can't be a target: `add` throws. A transpiler that
//! fails (its path names no function, it throws, its output is rejected) is reported to
//! the player ([`report`]) and its function stays as the transpilers before it left it.

mod api;
mod code_object;
mod report;

use std::collections::HashMap;

use squirrel::bytecode::{self, FunctionPath, FunctionProto};
use squirrel::{SQVM, SqClass, SqStrongRef};

pub(crate) use api::install;
use code_object::CodeObject;

/// One `Transpiler.add`.
pub(crate) struct Registration {
	pub(crate) mod_id: String,
	pub(crate) function: FunctionPath,
	pub(crate) transpiler: SqStrongRef,
}

/// The transpilers registered for scripts not yet loaded, and the class of `_code`.
#[derive(Default)]
pub(crate) struct Transpilers {
	by_script: HashMap<String, Vec<Registration>>,
	code_class: Option<SqClass<CodeObject>>,
	/// Every failure reported so far, as reported.
	pub(crate) errors: Vec<String>,
}

impl Transpilers {
	/// Whether any transpiler targets `script`.
	pub(crate) fn targets(&self, script: &str) -> bool {
		self.by_script.contains_key(script)
	}
}

/// What `include` does with a script's closure when transpilers target it: the
/// closure its patched code makes. Failures are reported, never raised: the script
/// loads, with whatever patches succeeded.
pub(crate) fn patch<S: crate::source::ScriptSource>(
	vm: &SQVM,
	state: &crate::state::SharedState<S>,
	script: &str,
	closure: SqStrongRef,
) -> SqStrongRef {
	let (registrations, class) = {
		let mut st = state.borrow_mut();
		let registrations = st.transpilers.by_script.remove(script).unwrap_or_default();
		(registrations, st.transpilers.code_class.clone())
	};
	let Some(class) = class else {
		return closure;
	};
	let fail = |mod_id: &str, function: &str, message: &str| {
		let text = report::failure(mod_id, script, function, message);
		report::show(vm, &text);
		state.borrow_mut().transpilers.errors.push(text);
	};
	let original = match closure.write_closure(vm).map_err(|e| e.to_string()).and_then(|bytes| bytecode::decode(&bytes).map_err(|e| e.to_string())) {
		Ok(root) => root,
		Err(e) => {
			for r in &registrations {
				fail(&r.mod_id, &r.function.to_string(), &format!("the script's code can't be read: {e}"));
			}
			return closure;
		}
	};
	let mut root = original.clone();
	let mut changed = false;
	for r in registrations {
		let function = r.function.to_string();
		let indices = match r.function.indices(&root) {
			Ok(indices) => indices,
			Err(e) => {
				fail(&r.mod_id, &function, &e.to_string());
				continue;
			}
		};
		match run_one(vm, &class, &r, script, &function, at(&root, &indices).clone()) {
			Ok(patched) => {
				*at_mut(&mut root, &indices) = patched;
				changed = true;
			}
			Err(message) => fail(&r.mod_id, &function, &message),
		}
	}
	if !changed || root == original {
		return closure;
	}
	match vm.load_closure(&bytecode::encode(&root)) {
		Ok(patched) => patched,
		Err(e) => {
			fail("(all)", "", &format!("the patched script doesn't load: {e}"));
			closure
		}
	}
}

/// Run one transpiler on `function`'s code and give back what it left.
fn run_one(
	vm: &SQVM,
	class: &SqClass<CodeObject>,
	r: &Registration,
	script: &str,
	function: &str,
	proto: FunctionProto,
) -> Result<FunctionProto, String> {
	let code = class.instantiate(vm, CodeObject::new(proto, script, function));
	let result = r.transpiler.call(vm, (code.clone(),));
	// The object is spent either way: a transpiler that kept it can't change code
	// that has already loaded.
	let proto = class.with_payload(vm, &code, CodeObject::finish).flatten();
	result.map_err(|e| format!("the transpiler threw: {e}"))?;
	proto.ok_or_else(|| "the transpiler's code object was lost".to_string())
}

fn at<'a>(root: &'a FunctionProto, indices: &[usize]) -> &'a FunctionProto {
	indices.iter().fold(root, |f, &i| &f.functions[i])
}

fn at_mut<'a>(root: &'a mut FunctionProto, indices: &[usize]) -> &'a mut FunctionProto {
	indices.iter().fold(root, |f, &i| &mut f.functions[i])
}
