//! A file an archive lists but doesn't give: what the player is told, naming the file
//! and its archive, so a damaged mod can be found and downloaded again.

use std::path::Path;

use squirrel_bb::html_log::{self, Class};

/// Why an archive's entry doesn't read. The archive's index doesn't say which: a failed
/// read is a CRC that doesn't match, data that ends early or goes on past its declared
/// size or past what any game file holds (a deflate bomb), encryption, or a compression
/// other than the two this build reads.
pub(crate) const REASON: &str = "the file is damaged, or packed in a way the game can't read (only stored and deflated files are read)";

/// The entry `path` of `archive`, as messages name it.
pub(crate) fn file(path: &str, archive: &Path) -> String {
	format!("\"{path}\" in \"{}\"", archive.display())
}

/// The message for the entry `path` of `archive`, which lists it and doesn't give it.
pub(crate) fn message(path: &str, archive: &Path) -> String {
	format!("{}: {REASON}", file(path, archive))
}

/// Log that the entry `path` of `archive` doesn't read, as an error (to log.html and
/// stderr). [`DatArchive::read_or_report`](crate::DatArchive::read_or_report) does, once
/// per entry.
pub(crate) fn log(path: &str, archive: &Path) {
	html_log::engine(Class::Error, "Mods", &format!("Failed to read {}.", message(path, archive)));
}

/// The rows [`log`] writes while `f` runs, for tests (tests that use this run one at a
/// time: the log's tap is process-wide).
#[cfg(test)]
pub(crate) fn logged(f: impl FnOnce()) -> Vec<String> {
	use std::sync::{Arc, Mutex};
	static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());
	let _one = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
	let rows = Arc::new(Mutex::new(Vec::new()));
	let sink = rows.clone();
	html_log::set_tap(Some(Box::new(move |class, tag, text| {
		if class == Class::Error && tag == "Mods" {
			sink.lock().unwrap().push(String::from_utf8_lossy(text).into_owned());
		}
	})));
	f();
	html_log::set_tap(None);
	rows.lock().unwrap().clone()
}
