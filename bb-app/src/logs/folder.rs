//! Which folder `bb` keeps its log in (`log.html`, CEF's `cef.log`, `log.lock`, and
//! `logs/` with the earlier sessions' zips). In order, the first there is:
//!
//! 1. `--logs DIR`;
//! 2. `BB_LOGS_DIR` (set and not empty);
//! 3. on Windows, `battle-brothers-modern` in the original game's own folder
//!    (`Documents\Battle Brothers`, wherever Documents was moved, as for the saves:
//!    [`original::folder`](crate::saves::original::folder)): beside the original's own
//!    `log.html`, never the same file, where players and modders look for a log;
//! 4. bb's own folder (`squirrel_bb::platform::own_logs_dir`: `battle-brothers-modern`
//!    in the user's data folder).
//!
//! Elsewhere there's no 3: on macOS the original doesn't run; on Linux its folder is in
//! the Proton prefix of the Steam install played, which isn't known yet when the log
//! starts (the log starts first, so that the install's lookup is in it).
//!
//! The original's folder falls back to bb's own when it can't be made or written, and the
//! log says so (`Logs::start_in`): a player who double-clicks bb gets a log anyway. A
//! folder named by `--logs` or `BB_LOGS_DIR` has no fallback.

use std::path::PathBuf;

use squirrel_bb::platform::FOLDER;

/// What decides the folder, each `None` when not given.
#[derive(Clone, Debug, Default)]
pub struct Inputs {
	/// `--logs`.
	pub argument: Option<PathBuf>,
	/// `BB_LOGS_DIR`.
	pub env: Option<PathBuf>,
	/// The original's own folder, or why it isn't used.
	pub original: Option<Result<PathBuf, String>>,
	/// bb's own folder (`None`: the system has no data folder).
	pub own: Option<PathBuf>,
}

/// The folder chosen, why, and the folder to log in if it can't be used.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Chosen {
	pub dir: PathBuf,
	pub why: String,
	/// bb's own folder, when the original's is chosen (only then is there one).
	pub fallback: Option<PathBuf>,
}

impl Chosen {
	/// Where memory snapshots go (`crate::memory_snapshot`), with the log kept in `used`
	/// (the folder chosen, or its fallback): beside the log, except in the original's
	/// folder. That one is in Windows' Documents, which OneDrive often syncs, and a
	/// snapshot can take tens of MB, a V8 heap snapshot 100 MB and more: they go in bb's
	/// own folder then (the fallback), as the log does when it can't be kept there.
	pub fn snapshots_dir(&self, used: &std::path::Path) -> PathBuf {
		self.fallback.clone().unwrap_or_else(|| used.to_path_buf())
	}
}

/// The first folder [`Inputs`] gives, in the order above; `None` (no log file) without
/// any.
pub fn choose(inputs: Inputs) -> Option<Chosen> {
	let given = |dir: PathBuf, why: &str| Some(Chosen { dir, why: why.to_string(), fallback: None });
	if let Some(dir) = inputs.argument {
		return given(dir, "--logs");
	}
	if let Some(dir) = inputs.env {
		return given(dir, "BB_LOGS_DIR");
	}
	let not_original = match inputs.original {
		Some(Ok(original)) => {
			let why = "the original game's folder".to_string();
			return Some(Chosen { dir: original.join(FOLDER), why, fallback: inputs.own });
		}
		Some(Err(why)) => why,
		None => "no folder of the original's".to_string(),
	};
	let dir = inputs.own?;
	Some(Chosen { dir, why: format!("bb's own folder: {not_original}"), fallback: None })
}

/// The inputs with `--logs`'s folder (`argument`): the environment's and the system's.
/// The original's folder is only looked for when neither names one.
pub fn inputs(argument: Option<PathBuf>) -> Inputs {
	let env = std::env::var_os("BB_LOGS_DIR").filter(|v| !v.is_empty()).map(PathBuf::from);
	let original = (argument.is_none() && env.is_none()).then(original);
	Inputs { argument, env, original, own: squirrel_bb::platform::own_logs_dir() }
}

/// The original's own folder, or why bb's log doesn't go there.
#[cfg(windows)]
fn original() -> Result<PathBuf, String> {
	crate::saves::original::folder()
}

#[cfg(target_os = "macos")]
fn original() -> Result<PathBuf, String> {
	Err("the original game doesn't run on macOS".to_string())
}

#[cfg(not(any(windows, target_os = "macos")))]
fn original() -> Result<PathBuf, String> {
	Err("the original's folder on Linux is in the Proton prefix of the install played, not known yet".to_string())
}

#[cfg(test)]
mod tests {
	use super::*;

	fn all() -> Inputs {
		Inputs {
			argument: Some("/arg".into()),
			env: Some("/env".into()),
			original: Some(Ok("/docs/Battle Brothers".into())),
			own: Some("/own".into()),
		}
	}

	#[test]
	fn the_first_given_wins_in_order() {
		let mut i = all();
		let chosen = choose(i.clone()).unwrap();
		assert_eq!((chosen.dir, chosen.fallback), ("/arg".into(), None));
		i.argument = None;
		let chosen = choose(i.clone()).unwrap();
		assert_eq!((chosen.dir, chosen.fallback), ("/env".into(), None));
		i.env = None;
		let chosen = choose(i.clone()).unwrap();
		assert_eq!(chosen.dir, PathBuf::from("/docs/Battle Brothers/battle-brothers-modern"));
		assert_eq!(chosen.fallback, Some("/own".into()));
		i.original = Some(Err("not on this system".into()));
		let own = choose(i.clone()).unwrap();
		assert_eq!((own.dir, own.fallback), ("/own".into(), None));
		assert!(own.why.contains("not on this system"), "{}", own.why);
		i.own = None;
		assert_eq!(choose(i), None);
	}

	/// Memory snapshots go beside the log, except in the original's folder (OneDrive's,
	/// often): in bb's own then.
	#[test]
	fn memory_snapshots_stay_out_of_the_originals_folder() {
		let mut i = all();
		let chosen = choose(i.clone()).unwrap();
		assert_eq!(chosen.snapshots_dir(&chosen.dir), PathBuf::from("/arg"));
		i.argument = None;
		i.env = None;
		let chosen = choose(i.clone()).unwrap();
		assert_eq!(chosen.snapshots_dir(&chosen.dir), PathBuf::from("/own"));
		// The original's folder couldn't be used: the log is in bb's own too.
		assert_eq!(chosen.snapshots_dir(std::path::Path::new("/own")), PathBuf::from("/own"));
		i.original = Some(Err("not on this system".into()));
		let own = choose(i).unwrap();
		assert_eq!(own.snapshots_dir(&own.dir), PathBuf::from("/own"));
		// No folder of bb's own: beside the log, wherever it is.
		let i = Inputs { argument: None, env: None, own: None, ..all() };
		let chosen = choose(i).unwrap();
		assert_eq!(chosen.snapshots_dir(&chosen.dir), chosen.dir);
	}

	#[test]
	fn the_original_without_a_data_folder_has_no_fallback() {
		let i = Inputs { argument: None, env: None, own: None, ..all() };
		let chosen = choose(i).unwrap();
		assert_eq!(chosen.dir, PathBuf::from("/docs/Battle Brothers/battle-brothers-modern"));
		assert_eq!(chosen.fallback, None);
	}

	#[test]
	fn a_given_folder_skips_the_original() {
		assert_eq!(inputs(Some("/arg".into())).original, None);
	}

	#[cfg(not(windows))]
	#[test]
	fn off_windows_the_log_is_in_bbs_own_folder() {
		assert!(original().is_err());
	}
}
