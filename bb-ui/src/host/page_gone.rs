//! The page's renderer process ended: it crashed, or the system ended it (a machine out
//! of memory ends the largest process). The game's UI went with it, and nothing brings
//! it back: the browser keeps no page, and the screens the scripts connected are gone.
//!
//! The host remembers it once any of its waits sees it ([`UiHost::page_went`]). From then
//! on a call into the page or a park fails at once, where it would wait a call's time on
//! a process that can't answer, and the session's game frames end with an error that
//! says what happened and what to do ([`UiSession::page_alive`]): the game's loop stops
//! on it, and its owner shows it to the player (`bb` in its window for an error that ends
//! the game).

use super::{UiHost, UiSession};

/// What a session's error starts with once the page's process has ended.
pub const PAGE_GONE: &str = "the game's interface stopped working: its browser process ended";

/// Why the renderer process ended, from what Chromium says (`why`) and its exit code.
/// Chromium's text can be the code alone (`9` for a process the system killed), which is
/// then said once.
pub(super) fn ended_why(why: &str, code: i32) -> String {
	let why = why.trim();
	if why.is_empty() || why == code.to_string() {
		format!("code {code}")
	} else {
		format!("{why} (code {code})")
	}
}

impl UiHost {
	/// The page's renderer process ended, because of `why`: nothing waits in it any
	/// more, and nothing will answer.
	pub(super) fn page_went(&self, why: &str) {
		self.gone.borrow_mut().get_or_insert_with(|| why.to_string());
		drop(self.pending.take());
		self.forget_late_results();
		self.parked.set(false);
		self.park_sent.set(None);
	}

	/// Why the page's renderer process ended, if it has (as Chromium says it, with its
	/// exit code).
	pub fn page_gone(&self) -> Option<String> {
		self.gone.borrow().clone()
	}

	/// An error if the page's process has ended: for what would wait on it.
	pub(super) fn page_there(&self) -> Result<(), String> {
		match self.gone.borrow().as_ref() {
			Some(why) => Err(format!("the page crashed: {why}")),
			None => Ok(()),
		}
	}
}

impl UiSession {
	/// An error once the page's process has ended, for the player: what happened, and
	/// what to do. The game's frames return it ([`step`](Self::step),
	/// [`step_unparked`](Self::step_unparked), [`run_frames`](Self::run_frames)).
	pub fn page_alive(&self) -> Result<(), String> {
		let Some(why) = self.host().page_gone() else { return Ok(()) };
		// What the page sent last, its end among it, reaches the log before the error.
		for event in self.host().poll() {
			self.handle(event);
		}
		Err(format!(
			"{PAGE_GONE} ({why}). Start the game again to go on from your last save. If it happens again, the \
			 computer may be running out of memory: closing other programs can help. cef.log, beside log.html, \
			 has the browser's own account."
		))
	}
}

#[cfg(test)]
mod tests {
	use super::ended_why;

	/// The exit code is said once, however Chromium says why.
	#[test]
	fn the_exit_code_is_said_once() {
		assert_eq!(ended_why("9", 9), "code 9");
		assert_eq!(ended_why("", 9), "code 9");
		assert_eq!(ended_why("out of memory", 1), "out of memory (code 1)");
	}
}
