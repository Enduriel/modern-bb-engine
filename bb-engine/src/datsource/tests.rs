use squirrel_bb::{LoadedScript, ScriptSource};

use super::*;
use crate::test_game::{Game, MID, NEW, OLD};
use crate::vfs::raw_zip::RawEntry;

/// The file `path`'s script loads from, and the label of where: "data" or the archive's
/// file name.
fn chosen(game: &Game, path: &str) -> Option<(String, String)> {
	let source = game.source();
	source.with_archives(|archives| {
		let (name, place) = source.script_file(archives, path)?;
		let at = match place {
			Place::Dir(_) => "data".to_string(),
			Place::Archive(i) => archives[i].path().file_name().unwrap().to_string_lossy().into_owned(),
		};
		Some((name, at))
	})
}

fn pair(name: &str, at: &str) -> Option<(String, String)> {
	Some((name.to_string(), at.to_string()))
}

#[test]
fn the_data_folder_comes_before_the_archives_and_the_install_folder_is_not_read() {
	let mut game = Game::new("search-order");
	game.zip("mod_a.zip", &[("scripts/a.nut", b"zip a", MID), ("scripts/b.nut", b"zip b", MID), ("x.txt", b"zip", MID)])
		.zip("mod_b.zip", &[("scripts/c.nut", b"zip b", MID)])
		.zip("mod_c.zip", &[("scripts/c.nut", b"zip c", MID)])
		.loose("data/scripts/a.nut", b"loose a", 2021)
		.loose("scripts/b.nut", b"loose b", 2021)
		.loose("data/x.txt/y", b"", 2021)
		.loose("data/y.txt", b"data", 2021)
		.loose("y.txt", b"install", 2021)
		.loose("z.txt", b"install", 2021)
		.loose("scripts/z.nut", b"install", 2021);
	assert_eq!(chosen(&game, "scripts/a"), pair("scripts/a.nut", "data"));
	assert_eq!(chosen(&game, "scripts/b"), pair("scripts/b.nut", "mod_a.zip"));
	assert_eq!(chosen(&game, "scripts/c"), pair("scripts/c.nut", "mod_c.zip"), "the last archive wins");
	let source = game.source();
	assert_eq!(source.read_file("y.txt").as_deref(), Some(&b"data"[..]));
	assert_eq!(source.read_file("z.txt"), None, "the install folder isn't read");
	assert!(source.load("scripts/z").is_none());
	assert_eq!(source.read_file("x.txt").as_deref(), Some(&b"zip"[..]), "a folder of that name is not a file");
	assert!(matches!(source.load("scripts/a"), Some(LoadedScript::Source(s)) if s == b"loose a"));
}

#[test]
fn of_a_scripts_nut_and_cnut_the_newer_wins_and_a_tie_loads_the_cnut() {
	let mut game = Game::new("nut-or-cnut");
	game.zip("data_001.dat", &[("scripts/v.cnut", b"", MID), ("scripts/w.cnut", b"", MID), ("scripts/x.cnut", b"", MID)])
		.zip("mod_a.zip", &[("scripts/e.nut", b"", NEW), ("scripts/f.cnut", b"", MID), ("scripts/x.nut", b"", NEW)])
		.zip("mod_b.zip", &[
			("scripts/e.cnut", b"", OLD),
			("scripts/f.nut", b"", MID),
			("scripts/v.nut", b"", OLD),
			("scripts/w.nut", b"", NEW),
			("scripts/x.nut", b"", OLD),
		]);
	// A newer .nut wins whichever archive comes later; a tie loads the .cnut.
	assert_eq!(chosen(&game, "scripts/e"), pair("scripts/e.nut", "mod_a.zip"));
	assert_eq!(chosen(&game, "scripts/f"), pair("scripts/f.cnut", "mod_a.zip"));
	// A mod's .nut replaces vanilla's .cnut only when newer.
	assert_eq!(chosen(&game, "scripts/v"), pair("scripts/v.cnut", "data_001.dat"));
	assert_eq!(chosen(&game, "scripts/w"), pair("scripts/w.nut", "mod_b.zip"));
	// The .nut compared is the one the search order picks (mod_b's, older), not the newest.
	assert_eq!(chosen(&game, "scripts/x"), pair("scripts/x.cnut", "data_001.dat"));
}

#[test]
fn loose_scripts_compare_by_their_file_times() {
	let mut game = Game::new("loose-times");
	game.zip("mod_a.zip", &[("scripts/f.cnut", b"", MID), ("scripts/g.nut", b"", MID)])
		.loose("data/scripts/f.nut", b"", 2025)
		.loose("data/scripts/g.cnut", b"", 2025)
		.loose("data/scripts/m.cnut", b"", 2025)
		.loose("data/scripts/m.nut", b"", 2025);
	assert_eq!(chosen(&game, "scripts/f"), pair("scripts/f.nut", "data"));
	assert_eq!(chosen(&game, "scripts/g"), pair("scripts/g.cnut", "data"));
	assert_eq!(chosen(&game, "scripts/m"), pair("scripts/m.cnut", "data"));
	assert_eq!(chosen(&game, "scripts/none"), None);
}

#[test]
fn a_script_whose_file_doesnt_load_is_not_a_missing_script() {
	let mut game = Game::new("load-failure");
	game.zip("mod_a.zip", &[("scripts/text.cnut", b"source, renamed", MID), ("scripts/fine.nut", b"x <- 1", MID)])
		// A compression this build doesn't read, and a compiled script cut short.
		.raw_zip("mod_b.zip", &[RawEntry::stored("scripts/packed.nut", b"x <- 1").method(12), RawEntry::stored("scripts/cut.cnut", &[0xFA, 0xFA, b'R', b'I'])])
		.loose("data/scripts/loose.cnut", b"not bytecode", 2021);
	let source = game.source();
	let failure = |path: &str| {
		assert!(source.load(path).is_none(), "{path} loads");
		source.load_failure(path).unwrap_or_else(|| panic!("{path}: no reason"))
	};
	let text = failure("scripts/text");
	assert!(text.file.starts_with("\"scripts/text.cnut\" in \"") && text.file.ends_with("mod_a.zip\""), "{}", text.file);
	assert_eq!(text.reason, "not a compiled closure (missing 0xFAFA tag)");
	let packed = failure("scripts/packed");
	assert!(packed.file.starts_with("\"scripts/packed.nut\" in \"") && packed.file.ends_with("mod_b.zip\""), "{}", packed.file);
	assert!(packed.reason.contains("damaged, or packed in a way"), "{}", packed.reason);
	assert_eq!(failure("scripts/cut").reason, "unexpected end of cnut");
	let loose = failure("scripts/loose");
	assert!(loose.file.ends_with("loose.cnut\"") && !loose.file.contains(" in "), "{}", loose.file);
	// A script that loads, and one no file provides, have no failure.
	assert!(source.load("scripts/fine").is_some() && source.load_failure("scripts/fine").is_none());
	assert!(source.load("scripts/none").is_none() && source.load_failure("scripts/none").is_none());
}

#[test]
fn a_file_that_doesnt_read_is_not_replaced_by_an_earlier_archives() {
	let mut game = Game::new("unreadable-file");
	game.zip("data_001.dat", &[("gfx/masks/hex_mask.0", b"vanilla", MID)])
		.raw_zip("mod_a.zip", &[RawEntry::stored("gfx/masks/hex_mask.0", b"mod").method(12)]);
	let source = game.source();
	let rows = crate::unreadable::logged(|| {
		assert_eq!(source.read_file("gfx/masks/hex_mask.0"), None);
		assert_eq!(source.read_file("gfx/masks/hex_mask.0"), None, "asked for again");
	});
	let rows: Vec<&String> = rows.iter().filter(|row| row.contains("bb-test-game-unreadable-file-")).collect();
	assert_eq!(rows.len(), 1, "logged once: {rows:?}");
	assert!(rows[0].starts_with("Failed to read \"gfx/masks/hex_mask.0\" in \"") && rows[0].contains("mod_a.zip\": the file is damaged"), "{}", rows[0]);
}

#[test]
fn a_file_that_doesnt_read_is_logged_again_by_the_next_boot() {
	let mut game = Game::new("unreadable-again");
	game.raw_zip("mod_a.zip", &[RawEntry::stored("gfx/a.png", b"mod").method(12)]);
	let boot = || {
		let rows = crate::unreadable::logged(|| assert_eq!(game.source().read_file("gfx/a.png"), None));
		rows.iter().filter(|row| row.contains("bb-test-game-unreadable-again-")).count()
	};
	assert_eq!(boot(), 1);
	// Another boot in the same process (a test, a relaunch into a new log) opens the
	// archives again, and logs it again.
	assert_eq!(boot(), 1);
}
