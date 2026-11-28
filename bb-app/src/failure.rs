//! What the player is told when bb can't go on: every error that ends its start or its
//! run, and a panic, in a message box ([`requirements::dialog`]) besides stderr and the
//! log, since a player who double-clicked bb sees neither. Not the command line's
//! errors (an unknown argument, a bad value, `--data` or `BB_DATA_DIR` naming no
//! install): a double-click passes none, so they go to stderr only (`main.rs`).
//!
//! - A machine that can't run the game: what it lacks, and the minimum requirements
//!   ([`requirements::explain`]).
//! - Any other error as bb starts: what it was, the game's folder bb was running (its
//!   files may be damaged: Steam can check them), and where the log is. When the error
//!   names the archive that didn't open ([`named_archive`]), what to do about that
//!   file instead: a mod's zip is removed or downloaded again (Steam's check doesn't
//!   cover it), one of the game's own is Steam's to repair.
//! - Any other error once the game runs (playing, or quitting): what it was, and where
//!   the log is. Not the game's files: they loaded. (A script error doesn't end the game
//!   then: it is logged and the game goes on, as the original's, see
//!   `squirrel_bb::ScriptErrors`.)
//! - A panic: what it was and where the log is, as a crash, once. Except one in work
//!   that may fail without ending the game ([`catch`]: a memory snapshot's part): that
//!   is an error of the work's, in words, with no message box or crash line.

use std::cell::{Cell, RefCell};
use std::path::Path;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

use crate::requirements;

/// When the error that ends bb came.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum When {
	/// As bb started: finding the game, its files, the window, the scripts' boot (and
	/// the campaign `--new-campaign` starts).
	Starting,
	/// Once the game ran: playing, or quitting.
	Running,
}

/// The message box's title for `error`, which came `when` (a machine that can't run
/// the game can't start it, whenever that shows).
pub fn title(error: &str, when: When) -> &'static str {
	match when {
		When::Running if requirements::explain(error, None).is_none() => "Battle Brothers stopped",
		_ => "Battle Brothers can't start",
	}
}

/// The player's message for `error`, which came `when`, with the game's data folder bb
/// was running if it had found one (as it starts), and the log's folder if there is one.
pub fn message(error: &str, when: When, data_dir: Option<&Path>, logs: Option<&Path>) -> String {
	if let Some(text) = requirements::explain(error, logs) {
		return text;
	}
	let mut text = match when {
		When::Starting => format!("Battle Brothers couldn't start: {error}"),
		When::Running => format!("Battle Brothers stopped on an error: {error}"),
	};
	if let Some(archive) = named_archive(error, data_dir).filter(|_| when == When::Starting) {
		text.push_str(&format!("\n\n{}", archive.advice()));
	} else if let Some(data) = data_dir.filter(|_| when == When::Starting) {
		text.push_str(&format!(
			"\n\nIt was running the game's files in {}. If they're damaged, Steam can check them: the \
			 game's Properties, Installed Files, Verify integrity of game files.",
			data.display()
		));
	}
	if let Some(logs) = logs {
		text.push_str(&format!("\n\nDetails: log.html in {}", logs.display()));
	}
	text
}

/// An archive an error names as the one that couldn't be opened or read.
#[derive(Debug, PartialEq, Eq)]
struct NamedArchive<'a> {
	path: &'a Path,
	/// A mod's zip, rather than one of the game's own `.dat` archives.
	is_mod: bool,
}

/// The archive `error` names, if it does: the engine's errors for an archive start with
/// its path (`<path>: <what went wrong>`, see `bb_engine::DatArchive::open`). The path
/// is taken from where `data_dir` starts in the error, if it is in there, else from the
/// error's start, up to the first `.zip` or `.dat` that a colon follows.
fn named_archive<'a>(error: &'a str, data_dir: Option<&Path>) -> Option<NamedArchive<'a>> {
	let lower = error.to_ascii_lowercase();
	let (end, is_mod) = [(".zip: ", true), (".dat: ", false)]
		.into_iter()
		.filter_map(|(extension, is_mod)| lower.find(extension).map(|at| (at + ".zip".len(), is_mod)))
		.min()?;
	let start = data_dir.and_then(Path::to_str).and_then(|dir| error[..end].find(dir)).unwrap_or(0);
	Some(NamedArchive { path: Path::new(&error[start..end]), is_mod })
}

impl NamedArchive<'_> {
	/// What the player can do about it.
	fn advice(&self) -> String {
		let name = self.path.file_name().unwrap_or(self.path.as_os_str()).to_string_lossy();
		let folder = self.path.parent().filter(|p| !p.as_os_str().is_empty());
		let place = folder.map_or(String::new(), |f| format!(" from {}", f.display()));
		if self.is_mod {
			format!(
				"{name} is a mod's file, and it can't be read: it is damaged, incomplete (a download cut \
				 short) or not a zip archive. Remove it{place}, or download the mod again, then start the \
				 game again. Steam's check of the game's files doesn't cover mods."
			)
		} else {
			let place = folder.map_or(String::new(), |f| format!(" (in {})", f.display()));
			format!(
				"{name}{place} is one of the game's own files, and it can't be read. Steam can repair it: \
				 the game's Properties, Installed Files, Verify integrity of game files. A copy of the game \
				 that isn't Steam's needs installing again."
			)
		}
	}
}

/// Show a panic in the message box too, once (a panic on another thread while the
/// first one's box is up adds none). Call once, in the game's own process (not the
/// browser's child processes).
pub fn show_panics(logs: Option<std::path::PathBuf>) {
	let default = std::panic::take_hook();
	std::panic::set_hook(Box::new(move |info| {
		if CATCHING.get() {
			CAUGHT.replace(Some(info.to_string()));
			return;
		}
		default(info);
		// A panic in a native function is a script error, not a crash (the game goes on).
		if squirrel::in_native_call() {
			return;
		}
		// Taken, not borrowed: it runs once, for the first panic that gets this far, and
		// nothing is locked while it runs.
		let before = BEFORE_CRASH_BOX.lock().unwrap_or_else(|e| e.into_inner()).take();
		if let Some(before) = before {
			before(info);
		}
		show_crash(&info.to_string(), logs.as_deref());
	}));
}

/// What runs before a panic's message box, on the panicking thread.
static BEFORE_CRASH_BOX: Mutex<Option<Box<dyn FnOnce(&std::panic::PanicHookInfo<'_>) + Send>>> = Mutex::new(None);

/// Run `before` ahead of a panic's message box, on the thread that panicked, with the
/// panic (the last one set; once, for the first panic that shows a box): the game's
/// window gets out of the box's way with it.
///
/// It runs inside the panic hook, where a panic can't be caught: one in `before` ends
/// the process at once, with no box. So `before` does only what can't panic where it is
/// called, and leaves alone what the panic may have left half done (see
/// [`panicked_in`]).
pub fn before_crash_box(before: impl FnOnce(&std::panic::PanicHookInfo<'_>) + Send + 'static) {
	*BEFORE_CRASH_BOX.lock().unwrap_or_else(|e| e.into_inner()) = Some(Box::new(before));
}

/// Whether the panic `info` came from the source of the crate `name` (a dependency's,
/// as cargo unpacks it: `<name>-<version>` in its registry, or a checkout named `name`).
/// A library that panicked may hold its own locks where it did, and calling it again
/// on that thread would wait on them for ever.
pub fn panicked_in(info: &std::panic::PanicHookInfo<'_>, name: &str) -> bool {
	info.location().is_some_and(|at| in_crate(at.file(), name))
}

fn in_crate(file: &str, name: &str) -> bool {
	file.split(['/', '\\']).any(|part| {
		part == name || part.strip_prefix(name).and_then(|rest| rest.strip_prefix('-')).is_some_and(|v| v.starts_with(|c: char| c.is_ascii_digit()))
	})
}

thread_local! {
	/// Whether this thread runs work that may fail without ending the game ([`catch`]).
	static CATCHING: Cell<bool> = const { Cell::new(false) };
	/// The panic that work met, as the hook saw it (with where it came from).
	static CAUGHT: RefCell<Option<String>> = const { RefCell::new(None) };
}

/// Run `f`, whose failure needn't end the game: a panic in it is its error, in words,
/// and goes no further (no message box, no crash line in the log, the game goes on).
pub fn catch<R>(f: impl FnOnce() -> R) -> Result<R, String> {
	let outer = CATCHING.replace(true);
	let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(f));
	CATCHING.set(outer);
	result.map_err(|payload| {
		CAUGHT.take().unwrap_or_else(|| {
			let text = payload.downcast_ref::<&str>().map(|s| s.to_string()).or_else(|| payload.downcast_ref::<String>().cloned());
			format!("panicked: {}", text.unwrap_or_default())
		})
	})
}

/// Tell the player bb crashed (`what` went wrong; `logs`: the log's folder), in the
/// message box, once in the process: a panic, or a native crash on Windows
/// (`win_process::crash`); a second crash while the first one's box is up adds none.
pub fn show_crash(what: &str, logs: Option<&Path>) {
	static SHOWN: AtomicBool = AtomicBool::new(false);
	if SHOWN.swap(true, Ordering::Relaxed) {
		return;
	}
	let mut text = format!("Battle Brothers crashed: {what}");
	if let Some(logs) = logs {
		text.push_str(&format!("\n\nDetails: log.html in {}", logs.display()));
	}
	requirements::dialog::show("Battle Brothers crashed", &text);
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn a_panic_is_placed_in_the_crate_whose_source_it_came_from() {
		let registry = "/home/p/.cargo/registry/src/index.crates.io-1949cf8c6b5b557f";
		assert!(in_crate(&format!("{registry}/winit-0.30.13/src/platform_impl/linux/x11/window.rs"), "winit"));
		assert!(in_crate(r"C:\Users\p\.cargo\registry\src\index\winit-0.30.13\src\window.rs", "winit"));
		assert!(in_crate("/home/p/.cargo/git/checkouts/winit/abc123/src/window.rs", "winit"));
		assert!(!in_crate(&format!("{registry}/winit-x11-helper-0.1.0/src/lib.rs"), "winit"));
		assert!(!in_crate("bb-app/src/app.rs", "winit"));
		assert!(!in_crate("/rustc/abc/library/core/src/option.rs", "winit"));
	}

	#[test]
	fn a_caught_panic_is_an_error() {
		assert_eq!(catch(|| 3), Ok(3));
		let error = catch(|| -> u32 { panic!("the part broke") }).unwrap_err();
		assert!(error.contains("the part broke"), "{error}");
	}

	#[test]
	fn any_error_says_what_it_was_and_where_to_look() {
		let text = message("the scripts didn't boot", When::Starting, Some(Path::new("/games/BB/data")), Some(Path::new("/logs")));
		assert!(text.starts_with("Battle Brothers couldn't start: the scripts didn't boot"), "{text}");
		assert!(text.contains("/games/BB/data") && text.contains("Verify integrity"), "{text}");
		assert!(text.ends_with("log.html in /logs"), "{text}");
		assert_eq!(message("unknown argument --x", When::Starting, None, None), "Battle Brothers couldn't start: unknown argument --x");
		assert_eq!(title("data_003.dat: invalid zip", When::Starting), "Battle Brothers can't start");
	}

	/// A mod's zip that doesn't open is named, with what helps: Steam's check of the
	/// game's files, the advice for every other start failure, never touches a mod.
	#[test]
	fn a_mods_broken_zip_is_named_with_advice_for_a_mod() {
		let data = Path::new("/games/BB/data");
		let error = "/games/BB/data/mod_legends.zip: not a zip archive: no end of central directory";
		let text = message(error, When::Starting, Some(data), Some(Path::new("/logs")));
		assert!(text.starts_with(&format!("Battle Brothers couldn't start: {error}")), "{text}");
		assert!(text.contains("mod_legends.zip is a mod's file") && text.contains("Remove it from /games/BB/data,"), "{text}");
		assert!(text.contains("download the mod again"), "{text}");
		assert!(!text.contains("Verify integrity"), "{text}");
		assert!(text.ends_with("log.html in /logs"), "{text}");
		// Mounted from another folder (`--mods-dir`), under another error's words, in capitals.
		let elsewhere = named_archive("/mods/Mod_MSU.ZIP: unexpected end of file", Some(data)).expect("named");
		assert_eq!(elsewhere, NamedArchive { path: Path::new("/mods/Mod_MSU.ZIP"), is_mod: true });
		let wrapped = named_archive("the page: /games/BB/data/mod_a.zip: cut short", Some(data)).expect("named");
		assert_eq!(wrapped.path, Path::new("/games/BB/data/mod_a.zip"));
	}

	#[test]
	fn a_broken_game_archive_is_named_with_steams_check() {
		let data = Path::new("/games/BB/data");
		let text = message("/games/BB/data/data_003.dat: invalid zip", When::Starting, Some(data), None);
		assert!(text.contains("data_003.dat (in /games/BB/data) is one of the game's own files"), "{text}");
		assert!(text.contains("Verify integrity") && !text.contains("a mod"), "{text}");
		// An error that names no archive, and one once the game runs, get no such advice.
		assert_eq!(named_archive("a script read data_001.dat and failed", Some(data)), None);
		let running = message("/games/BB/data/mod_a.zip: cut short", When::Running, Some(data), None);
		assert_eq!(running, "Battle Brothers stopped on an error: /games/BB/data/mod_a.zip: cut short");
	}

	#[test]
	fn an_error_once_the_game_runs_is_not_a_start_and_not_its_files() {
		let text = message("the surface was lost", When::Running, Some(Path::new("/games/BB/data")), Some(Path::new("/logs")));
		assert_eq!(text, "Battle Brothers stopped on an error: the surface was lost\n\nDetails: log.html in /logs");
		assert!(!text.contains("start") && !text.contains("Verify integrity"), "{text}");
		assert_eq!(title("the surface was lost", When::Running), "Battle Brothers stopped");
	}

	#[test]
	fn a_hardware_failure_names_the_requirements() {
		let text = message(&requirements::unsupported("no Vulkan"), When::Running, None, None);
		assert!(text.contains(requirements::minimum()), "{text}");
		assert_eq!(title(&requirements::unsupported("no Vulkan"), When::Running), "Battle Brothers can't start");
	}
}
