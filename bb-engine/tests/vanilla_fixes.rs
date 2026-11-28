//! The engine's vanilla fixes (`squirrel_bb::VanillaFixes`) on the game's own scripts:
//! with them on, the game's preload (which loads every script) applies each one, and the
//! fixed functions behave as fixed; with them off (the engine's default, as the parity
//! tests run) none applies. Small copies of each case (already fixed, changed):
//! `squirrel-bb/tests/vanilla_fixes.rs`. With the reference mod corpus mounted (none of
//! its mods ships its own copy of a fixed script), each still applies. Skips without the
//! Steam install or the corpus.

use std::path::Path;

use bb_engine::mod_corpus::{self, CorpusError};
use bb_engine::{harness, tactical_player as player};
use squirrel_bb::{FixOutcome, VanillaFixes};

fn eval(engine: &harness::GameEngine, expr: &str) -> String {
	player::eval_string(engine, &format!("({expr}).tostring()")).unwrap().unwrap_or_default()
}

fn booted(fixes: VanillaFixes) -> Option<harness::GameEngine> {
	let data = Path::new(harness::STEAM_DATA_DIR);
	if !data.exists() {
		harness::skip(format!("{} not present", harness::STEAM_DATA_DIR));
		return None;
	}
	let archives = harness::data_archives(data).unwrap();
	let engine = harness::open_mounted(data, archives, move |c| c.vanilla_fixes = fixes.clone()).expect("open the install");
	harness::load_config(&engine).expect("the game's preload");
	Some(engine)
}

const RELATION: &str = r#"(function() { local f = ::new("scripts/factions/faction"); f.m.PlayerRelation = 47.67; f.addPlayerRelationEx(5.0); return f.m.PlayerRelation; })()"#;
const MORAL: &str = r#"(function() { local a = ::new("scripts/states/world/asset_manager"); a.m.MoralReputation = 50.5; a.addMoralReputation(1); return a.m.MoralReputation; })()"#;

const IDS: [&str; 7] = [
	"blood_decal_arguments",
	"ai_armor_priority",
	"thresh_ally_penalty",
	"relation_fraction",
	"moral_reputation_fraction",
	"stocks_fraction_on_load",
	"town_seeds_whole",
];

/// Each fix ran once and applied, and nothing failed or skipped.
fn all_applied(engine: &harness::GameEngine) {
	let outcomes = engine.modules().vanilla_fixes();
	let ids: Vec<&str> = outcomes.iter().map(|(id, _)| id.as_str()).collect();
	for id in IDS {
		assert!(ids.contains(&id), "{id} ran: {outcomes:?}");
	}
	assert!(outcomes.iter().all(|(_, o)| *o == FixOutcome::Applied), "{outcomes:#?}");
	assert_eq!(outcomes.len(), 7, "each once: {outcomes:?}");
	assert!(engine.modules().transpiler_errors().is_empty(), "{:?}", engine.modules().transpiler_errors());
	assert!(engine.modules().transpiler_skips().is_empty(), "{:?}", engine.modules().transpiler_skips());
}

#[test]
fn every_fix_applies_to_the_games_scripts() {
	let Some(engine) = booted(VanillaFixes::all()) else { return };
	all_applied(&engine);
	assert_eq!(eval(&engine, RELATION), "52.67");
	assert_eq!(eval(&engine, MORAL), "51.5");
}

#[test]
fn off_none_applies() {
	let Some(engine) = booted(VanillaFixes::default()) else { return };
	assert!(engine.modules().vanilla_fixes().is_empty());
	assert_eq!(eval(&engine, RELATION), "52", "the original's truncation");
	assert_eq!(eval(&engine, MORAL), "51");
}

/// The whole reference corpus over the game's archives, booted to the menu (the game's
/// preload, the mods' preload files and Modern Hooks' queue): the fixes still apply.
#[test]
fn every_fix_applies_with_the_corpus_mods() {
	let data = Path::new(harness::STEAM_DATA_DIR);
	if !data.exists() {
		return harness::skip(format!("{} not present", harness::STEAM_DATA_DIR));
	}
	let corpus = match mod_corpus::reference() {
		Ok(corpus) => corpus,
		Err(CorpusError::Absent(why)) => return harness::skip(why),
		Err(e) => panic!("{e}"),
	};
	let mut archives = harness::data_archives(data).unwrap();
	archives.extend(corpus.mods().iter().cloned());
	let engine = harness::open_mounted(data, archives, |c| c.vanilla_fixes = VanillaFixes::all()).expect("open the archives");
	harness::boot_menu(&engine).expect("boot the menu");
	all_applied(&engine);
	assert_eq!(eval(&engine, RELATION), "52.67");
}
