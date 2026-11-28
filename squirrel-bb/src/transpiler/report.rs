//! Reporting a transpiler that failed, or skipped its function (only logged, as a
//! warning: a skip is the transpiler saying the code isn't what it was written for).
//!
//! The original has no transpilers, so there is no behaviour to match. A failure is
//! logged as an error (log.html and the terminal)
//! and, when Modern Hooks is loaded (every mod that uses transpilers requires the
//! engine through it), shown in its popup with `::Hooks.error`, as Modern Hooks shows
//! a mod's failed hook.

use squirrel::{SQVM, SqTable};

use crate::html_log::{self, Class};

/// The text for a failure of `mod_id`'s transpiler on `function` in `script`.
pub(crate) fn failure(mod_id: &str, script: &str, function: &str, message: &str) -> String {
	let function = if function.is_empty() { "its top-level body".to_string() } else { format!("function \"{function}\"") };
	format!("Mod {mod_id}: the transpiler for {function} in \"{script}\" failed, so that function is left as it was. {message}")
}

/// The text for `mod_id`'s transpiler skipping `function` (`_code.skip(reason)`).
pub(crate) fn skipped(mod_id: &str, script: &str, function: &str, reason: &str) -> String {
	let function = if function.is_empty() { "its top-level body".to_string() } else { format!("function \"{function}\"") };
	format!("Mod {mod_id}: the transpiler for {function} in \"{script}\" skipped it, so that function is left as it was: {reason}")
}

/// Log `text` as an error and show it to the player.
pub(crate) fn show(vm: &SQVM, text: &str) {
	html_log::engine(Class::Error, "Transpiler", text);
	let hooks = SqTable::root(vm).get_ref("Hooks").and_then(|h| match h {
		squirrel::SqRef::Table(t) => Some(t.to_strong()),
		_ => None,
	});
	if let Some(hooks) = hooks
		&& hooks.as_table(vm).is_some_and(|t| t.contains("error"))
		&& let Err(e) = hooks.call_method(vm, "error", (text.to_string(),))
	{
		html_log::engine(Class::Error, "Transpiler", &format!("::Hooks.error failed: {e}"));
	}
}
