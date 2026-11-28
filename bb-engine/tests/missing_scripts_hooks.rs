//! A script that doesn't exist, with Modern Hooks loaded: the original gives `null` from
//! `inherit` and `new` (parity probe `menu/missing_scripts`, captured with Modern Hooks).
//! Modern Hooks replaces `::inherit` with a function that calls `::include` on the parent
//! first, so that holds only if `include` of a missing script doesn't throw either.
//!
//! Runs the game's preload with Modern Hooks from the reference mod corpus
//! (`bb_engine::mod_corpus`). Skips without the Steam install or the corpus.

use std::path::Path;

use bb_engine::{harness, tactical_player as player};

/// The engine with the game's files and Modern Hooks, after the game's preload; `None`
/// when skipped.
fn preloaded() -> Option<harness::GameEngine> {
	let data = Path::new(harness::STEAM_DATA_DIR);
	if !data.exists() {
		harness::skip(format!("{} not present", harness::STEAM_DATA_DIR));
		return None;
	}
	let hooks = match bb_engine::mod_corpus::reference() {
		Ok(corpus) => corpus.find("mod_modern_hooks").expect("Modern Hooks in the reference mod corpus").clone(),
		Err(bb_engine::mod_corpus::CorpusError::Absent(why)) => {
			harness::skip(why);
			return None;
		}
		Err(e) => panic!("{e}"),
	};
	let mut archives = harness::data_archives(data).unwrap();
	archives.push(hooks);
	let engine = harness::open_mounted(data, archives, |_| {}).expect("open with Modern Hooks");
	harness::load_config(&engine).expect("the game's preload");
	Some(engine)
}

/// What the probe logs for `body`: its result's type and value, or the error it threw.
fn probe(engine: &harness::GameEngine, body: &str) -> String {
	let expr = format!(
		r#"(function() {{ local v; try {{ v = (function() {{ {body} }})(); }} catch (e) {{ v = "ERROR " + e; }} return typeof v + " " + v; }})()"#
	);
	player::eval_string(engine, &expr).unwrap().unwrap_or_default()
}

#[test]
fn missing_scripts_give_null_under_modern_hooks() {
	let Some(engine) = preloaded() else {
		return;
	};
	// Modern Hooks' `inherit`, not the engine's.
	assert_eq!(probe(&engine, "return ::inherit.getinfos().native;"), "bool false");

	// The lines of `parity/goldens/menu/missing_scripts.txt`.
	assert_eq!(
		probe(&engine, r#"local c = ::inherit("scripts/nope/missing_base", {}); return c == null ? "null" : typeof c;"#),
		"string null"
	);
	assert_eq!(
		probe(&engine, r#"local x = ::new("scripts/skills/backgrounds/background.nope"); return x == null ? "null" : typeof x;"#),
		"string null"
	);
	assert_eq!(
		probe(&engine, r#"local x = ::new("scripts/nope/missing_thing"); return x.getID();"#),
		"string ERROR the index 'getID' does not exist"
	);

	// What Modern Hooks' `inherit` does first.
	assert_eq!(probe(&engine, r#"return ::include("scripts/nope/missing_base");"#), "null null");
}
