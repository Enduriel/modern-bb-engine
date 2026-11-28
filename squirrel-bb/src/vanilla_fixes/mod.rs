//! The engine's fixes of bugs in the game's own scripts: transpilers ([`crate::transpiler`])
//! registered before any script loads, so they apply whatever mods do, and first.
//!
//! Each fix (`fixes.nut`) says where the bug is in the function's code, what the code
//! looks like once fixed, and the change. When the script loads, a fix whose bug is there
//! is applied; one whose function already reads as fixed (the game fixed it, or another
//! transpiler did) or no longer reads as either (the function changed) skips it, logged
//! as a warning, and the game goes on. A fix never stops the game or shows an error.
//!
//! On by default in the game (`bb`, setting `fixes.vanilla`), each one can be turned off
//! by id (`fixes.vanilla_off`). The engine's own default ([`VanillaFixes::default`]) is
//! off: what the original does, as the tests that compare with it need.

use squirrel::{SQVM, SqArray, SqStrongRef, SqTable};

use crate::source::ScriptSource;
use crate::state::SharedState;
use crate::transpiler::{Owner, register_fix};

/// Which of the engine's vanilla fixes apply.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct VanillaFixes {
	/// Whether any do.
	pub on: bool,
	/// The ids of those that don't, when they're on.
	pub off: Vec<String>,
}

impl VanillaFixes {
	/// Every fix.
	pub fn all() -> VanillaFixes {
		VanillaFixes { on: true, off: Vec::new() }
	}

	fn wants(&self, id: &str) -> bool {
		self.on && !self.off.iter().any(|o| o == id)
	}
}

/// The fixes, as `fixes.nut` defines them.
const FIXES: &str = include_str!("fixes.nut");

/// What happened to a fix as its script loaded.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FixOutcome {
	/// The bug was there, and is fixed.
	Applied,
	/// The function already reads as fixed: the game fixed it, or a mod's own copy of the
	/// script did.
	AlreadyFixed,
	/// The function reads neither as the bug nor as fixed: it changed, and the fix left
	/// it alone. The reason says what the fix found.
	NotRecognised(String),
	/// The fix failed (it threw, or the code it made was rejected); the function is as it
	/// was.
	Failed(String),
}

impl FixOutcome {
	/// The outcome a fix's skip reason says.
	pub(crate) fn of_skip(reason: &str) -> FixOutcome {
		if reason == ALREADY_FIXED { FixOutcome::AlreadyFixed } else { FixOutcome::NotRecognised(reason.to_string()) }
	}
}

/// What a fix's skip reason says (`fixes.nut`'s wrapper gives one of these).
pub(crate) const ALREADY_FIXED: &str = "already fixed (by the game, or in a mod's own copy of the script)";
pub(crate) const NOT_RECOGNISED: &str = "the function has changed and this fix doesn't recognise it";

/// Register `fixes`' fixes for their scripts. Called before any game script runs.
pub(crate) fn register<S: ScriptSource>(vm: &SQVM, state: &SharedState<S>, fixes: &VanillaFixes) {
	if !fixes.on {
		return;
	}
	if let Err(e) = vm.run_script(FIXES, "vanilla_fixes.nut") {
		crate::html_log::engine(crate::html_log::Class::Error, "Vanilla fixes", &format!("the fixes don't load: {e}"));
		return;
	}
	let mut root = SqTable::root(vm);
	let Some(list) = root.get::<SqArray>("__bb_vanilla_fixes").map(|a| a.to_vec::<SqStrongRef>()) else { return };
	root.remove("__bb_vanilla_fixes");
	let wrapper = match wrapper(vm) {
		Ok(w) => w,
		Err(e) => {
			crate::html_log::engine(crate::html_log::Class::Error, "Vanilla fixes", &format!("the fixes don't load: {e}"));
			return;
		}
	};
	for fix in list {
		let field = |key: &str| fix.get_member::<String>(vm, key).unwrap_or_default();
		let id = field("id");
		if !fixes.wants(&id) {
			continue;
		}
		let transpiler = match wrapper.call_ret::<SqStrongRef, _>(vm, (fix.clone(),)) {
			Ok(Some(t)) => Ok(t),
			Ok(None) => Err("the wrapper made nothing".to_string()),
			Err(e) => Err(e),
		};
		let transpiler = match transpiler {
			Ok(t) => t,
			Err(e) => {
				crate::html_log::engine(crate::html_log::Class::Error, "Vanilla fixes", &format!("{id}: {e}"));
				continue;
			}
		};
		register_fix(state, Owner::Fix(id), &field("script"), &field("func"), transpiler);
	}
}

/// The function that makes a fix's transpiler: apply the fix where its bug is;
/// otherwise skip, saying whether the function is already fixed or changed.
fn wrapper(vm: &SQVM) -> Result<SqStrongRef, String> {
	let make = format!(
		r#"::__bb_vanilla_fix_wrap <- function( _fix ) {{
			return function( _code ) {{
				local at = _fix.bug(_code);
				if (at.len() != 0)
					return _fix.apply(_code, at);
				_code.skip(_fix.fixed(_code) ? "{ALREADY_FIXED}" : "{NOT_RECOGNISED}");
			}};
		}};"#
	);
	vm.run_script(&make, "vanilla_fixes.nut")?;
	let mut root = SqTable::root(vm);
	let wrapper = root.get::<SqStrongRef>("__bb_vanilla_fix_wrap").ok_or("no wrapper")?;
	root.remove("__bb_vanilla_fix_wrap");
	Ok(wrapper)
}
