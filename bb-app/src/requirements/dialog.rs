//! A message box for a start that can't go on, shown with what the system already has
//! (no crate): Windows' `MessageBoxW`; macOS's `osascript`; on Linux the first of
//! `zenity`, `kdialog` and `xmessage` that shows it (Steam's runtime and most desktops
//! have one), else nothing beyond stderr and the log. A tool that starts but can't open
//! its window (a GTK that doesn't load under the Steam runtime's libraries, no display
//! of its kind) hasn't shown it ([`shown`]): the next is tried.
//!
//! It waits until the player closes it, as the original's error boxes do.
//! `BB_ERROR_DIALOG=0` turns it off (the tests, which can't click it away), and so does
//! having no display to show it on.

/// Show `text` under `title` and wait until it is closed; whether one was shown.
pub fn show(title: &str, text: &str) -> bool {
	if std::env::var_os("BB_ERROR_DIALOG").is_some_and(|v| v == "0") {
		return false;
	}
	show_native(title, text)
}

#[cfg(all(unix, not(target_os = "macos")))]
fn show_native(title: &str, text: &str) -> bool {
	use std::process::{Command, Stdio};
	if std::env::var_os("DISPLAY").is_none() && std::env::var_os("WAYLAND_DISPLAY").is_none() {
		return false;
	}
	let tools: [(&str, Vec<String>); 3] = [
		("zenity", vec!["--error".into(), "--no-markup".into(), format!("--title={title}"), format!("--text={text}")]),
		("kdialog", vec!["--title".into(), title.into(), "--error".into(), text.into()]),
		("xmessage", vec!["-center".into(), "-title".into(), title.into(), text.into()]),
	];
	tools.into_iter().any(|(tool, args)| {
		let started = std::time::Instant::now();
		let status = Command::new(tool).args(args).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).status();
		status.is_ok_and(|status| shown(status.code(), started.elapsed()))
	})
}

/// How long a message box is up at the least before a player closes it: a tool that
/// ends sooner in failure never showed one.
#[cfg(any(test, all(unix, not(target_os = "macos"))))]
const READ_AT_LEAST: std::time::Duration = std::time::Duration::from_secs(1);

/// Whether a tool that ended with `code` (`None`: killed by a signal) after `ran` showed
/// its message box. 0 is the box's button. 1 is the box closed another way (its window's
/// close button, Escape) in all three tools, but also how they end when they can't
/// open a window at all (GTK and Xt without a display): then at once, which no player
/// closing a box is. Anything else is the tool's own failure (zenity's 255, a crash).
/// A player who does close the box within [`READ_AT_LEAST`] gets it once more, from the
/// next tool.
#[cfg(any(test, all(unix, not(target_os = "macos"))))]
fn shown(code: Option<i32>, ran: std::time::Duration) -> bool {
	match code {
		Some(0) => true,
		Some(1) => ran >= READ_AT_LEAST,
		_ => false,
	}
}

#[cfg(target_os = "macos")]
fn show_native(title: &str, text: &str) -> bool {
	// AppleScript string literals: backslashes and quotes escaped.
	let quote = |s: &str| format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\""));
	let script = format!("display alert {} message {} as critical", quote(title), quote(text));
	std::process::Command::new("osascript").args(["-e", &script]).status().is_ok()
}

#[cfg(windows)]
fn show_native(title: &str, text: &str) -> bool {
	use std::ffi::c_void;
	/// `MB_OK | MB_ICONERROR`.
	const STYLE: u32 = 0x10;
	#[link(name = "user32")]
	unsafe extern "system" {
		fn MessageBoxW(owner: *mut c_void, text: *const u16, caption: *const u16, style: u32) -> i32;
	}
	let wide = |s: &str| s.encode_utf16().chain(std::iter::once(0)).collect::<Vec<u16>>();
	let (text, title) = (wide(text), wide(title));
	// SAFETY: both strings are NUL-terminated UTF-16 that outlive the call; no owner.
	unsafe { MessageBoxW(std::ptr::null_mut(), text.as_ptr(), title.as_ptr(), STYLE) != 0 }
}

#[cfg(not(any(unix, windows)))]
fn show_native(_title: &str, _text: &str) -> bool {
	false
}

#[cfg(test)]
mod tests {
	use std::time::Duration;

	use super::*;

	/// A tool that couldn't open its window is not a message box shown: zenity's own
	/// error (255), a crash, and the exit 1 GTK and Xt make at once without a display.
	#[test]
	fn a_tool_that_failed_to_show_its_box_has_not_shown_it() {
		let (at_once, read) = (Duration::from_millis(40), Duration::from_secs(5));
		assert!(shown(Some(0), at_once) && shown(Some(0), read), "its button");
		assert!(shown(Some(1), read), "closed by its window's button");
		assert!(!shown(Some(1), at_once), "no display");
		assert!(!shown(Some(255), at_once) && !shown(Some(255), read), "zenity's error");
		assert!(!shown(None, read), "killed");
	}
}
