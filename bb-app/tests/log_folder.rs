//! A log folder that can't be made: bb logs in the fallback (bb's own folder, for the
//! original's), and the log says so; without a fallback (a folder `--logs` named) there's
//! no log. Folders of the test's own, never the player's.

use std::path::Path;

use bb_app::logs::{Logs, folder::Chosen};
use squirrel_bb::html_log::anonymise::Style;

/// `path` as the log shows it: the home folder as its placeholder.
fn shown(path: &Path) -> String {
	let home = std::env::home_dir().expect("a home folder");
	match path.strip_prefix(&home) {
		Ok(rest) => Path::new(Style::HOST.home_placeholder()).join(rest).display().to_string(),
		Err(_) => path.display().to_string(),
	}
}

#[test]
fn an_unusable_folder_falls_back_and_says_so() {
	let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("log-folder-{}", std::process::id()));
	let _ = std::fs::remove_dir_all(&root);
	std::fs::create_dir_all(&root).unwrap();
	// A folder under a file can't be made.
	std::fs::write(root.join("Battle Brothers"), "a file").unwrap();
	let unusable = root.join("Battle Brothers").join("battle-brothers-modern");
	let own = root.join("own");

	let given = Chosen { dir: unusable.clone(), why: "--logs".to_string(), fallback: None };
	let why = Logs::start_in(&given).err().expect("no log without a fallback");
	assert!(why.contains(&unusable.display().to_string()), "{why}");

	let chosen = Chosen { fallback: Some(own.clone()), ..given };
	let logs = Logs::start_in(&chosen).expect("the fallback's log");
	assert_eq!(logs.dir(), Some(own.as_path()));
	logs.close(None);
	let text = std::fs::read_to_string(own.join("log.html")).unwrap();
	assert!(text.contains(&format!("Using write path: {}", shown(&own))), "{text}");
	assert!(text.contains("The log could not be kept in "), "{text}");
	assert!(text.contains(&format!("it is in {} instead", shown(&own))), "{text}");
	assert!(!unusable.exists());
	std::fs::remove_dir_all(&root).unwrap();
}
