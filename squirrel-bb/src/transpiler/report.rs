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

/// The text for a failure of `who`'s transpiler (`Mod my_mod`, `Vanilla fix x`) on
/// `function` in `script`.
pub(crate) fn failure(who: &str, script: &str, function: &str, message: &str) -> String {
	let function = if function.is_empty() { "its top-level body".to_string() } else { format!("function \"{function}\"") };
	format!("{who}: the transpiler for {function} in \"{script}\" failed, so that function is left as it was. {message}")
}

/// The text for `script` failing to load once `who`'s transpilers (`Mod a, Mod b`)
/// patched it: it loads as it was, with none of the transpilers' changes.
pub(crate) fn script_failed(who: &str, script: &str, message: &str) -> String {
	format!("{who}: \"{script}\" can't load as the transpilers patched it, so it loads as it was, without any of their changes. {message}")
}

/// The text for `who`'s transpiler skipping `function` (`_code.skip(reason)`).
pub(crate) fn skipped(who: &str, script: &str, function: &str, reason: &str) -> String {
	let function = if function.is_empty() { "its top-level body".to_string() } else { format!("function \"{function}\"") };
	format!("{who}: the transpiler for {function} in \"{script}\" skipped it, so that function is left as it was: {reason}")
}

/// The text for the engine's vanilla fix `id` applied to `function` in `script`.
pub(crate) fn applied(id: &str, script: &str, function: &str) -> String {
	format!("Vanilla fix {id}: applied to function \"{function}\" in \"{script}\"")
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
