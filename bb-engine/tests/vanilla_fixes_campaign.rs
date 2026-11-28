//! The engine's vanilla fixes (`squirrel_bb::VanillaFixes`) in a running campaign, not on
//! copies of the functions: each with every fix on and with them off (the engine's
//! default, as the original). On their own scripts: `vanilla_fixes.rs`.
//!
//! - `relation_fraction`: a faction's relation, decayed by the world's daily update to a
//!   fraction, keeps the fraction across a change with the fix, loses it without.
//! - `stocks_fraction_on_load`: ammo, armour parts and medicine with fractions, saved and
//!   loaded: kept with the fix, truncated without.
//! - `town_seeds_whole`: a town's shop and roster seeds above 2^24, saved and loaded:
//!   exact with the fix, through an f32 without. The save stays the original's: the
//!   same file either way while the seeds are below 2^24, and only the seeds' bytes
//!   differ above it.
//!
//! Skips without the Steam install.

use std::path::{Path, PathBuf};

use bb_engine::{harness, tactical_player as player};
use squirrel_bb::VanillaFixes;

/// A folder of its own for the test's saves, removed again by `Drop`.
struct Folder(PathBuf);

impl Drop for Folder {
	fn drop(&mut self) {
		let _ = std::fs::remove_dir_all(&self.0);
	}
}

/// A new campaign with `fixes`, its saves in a folder of the test's own (`test`), the
/// engine's own random stream seeded so two runs are alike.
fn campaign(fixes: VanillaFixes, test: &str) -> Option<(harness::GameEngine, Folder)> {
	let dir = Path::new(harness::STEAM_DATA_DIR);
	if !dir.exists() {
		harness::skip(format!("{} not present", dir.display()));
		return None;
	}
	let folder = Folder(Path::new(env!("CARGO_TARGET_TMPDIR")).join(test));
	let _ = std::fs::remove_dir_all(&folder.0);
	std::fs::create_dir_all(&folder.0).unwrap();
	let mut engine = harness::open_install_with(dir, move |c| {
		c.vanilla_fixes = fixes;
		c.engine_seed = Some(20261109);
	})
	.expect("open install");
	engine.vm_mut().install_standard_error_handlers();
	engine.saves().set_directory(folder.0.clone());
	harness::boot_menu(&engine).expect("boot the menu");
	harness::prepare_new_campaign(&engine, "rust-engine-test").expect("prepare the campaign");
	harness::start_new_campaign(&engine).expect("startNewCampaign");
	Some((engine, folder))
}

fn run(engine: &harness::GameEngine, frames: u32) {
	for frame in 0..frames {
		harness::run_frame(engine, 1000.0 / 60.0).unwrap_or_else(|e| panic!("frame {frame}: {e}"));
	}
}

fn script(engine: &harness::GameEngine, what: &str, src: &str) {
	engine.run_script(src, what).unwrap_or_else(|e| panic!("{what}: {e}"));
}

fn string(engine: &harness::GameEngine, expr: &str) -> String {
	player::eval_string(engine, &format!("({expr}).tostring()")).unwrap().unwrap()
}

fn save(engine: &harness::GameEngine, name: &str) {
	script(engine, "save", &format!("::World.State.saveCampaign(\"{name}\");"));
}

fn load(engine: &harness::GameEngine, name: &str) {
	script(engine, "load", &format!("::World.State.m.CampaignLoadTime = -100.0; ::World.State.loadCampaign(\"{name}\");"));
}

/// The noble house first listed.
const HOUSE: &str = "::World.FactionManager.getFactionsOfType(::Const.FactionType.NobleHouse)[0]";

/// The relation of a running campaign's noble house: set to 60, decayed by the world's
/// daily update (the day's mark reset so it runs now), then raised by 5 through the
/// game's call. Answers `(decayed, after the change)`.
fn relation(fixes: VanillaFixes, test: &str) -> Option<(f64, f64)> {
	let (engine, _folder) = campaign(fixes, test)?;
	harness::unpause_world(&engine).expect("unpause");
	run(&engine, 60);
	script(&engine, "relation", &format!("{HOUSE}.setPlayerRelation(60.0); ::World.FactionManager.m.LastRelationUpdateDay = -1;"));
	let mut decayed: f64 = 60.0;
	for _ in 0..600 {
		run(&engine, 1);
		decayed = string(&engine, &format!("{HOUSE}.getPlayerRelation()")).parse().unwrap();
		if decayed != 60.0 {
			break;
		}
	}
	assert!(decayed < 60.0 && decayed.fract() != 0.0, "decayed to a fraction: {decayed}");
	script(&engine, "change", &format!("{HOUSE}.addPlayerRelation(5.0, \"bb probe\");"));
	run(&engine, 60);
	let after = string(&engine, &format!("{HOUSE}.getPlayerRelation()")).parse().unwrap();
	Some((decayed, after))
}

#[test]
fn a_decayed_relation_keeps_its_fraction_across_a_change() {
	let Some((decayed, after)) = relation(VanillaFixes::all(), "vanilla_fixes_relation_on") else { return };
	eprintln!("fixes on: decayed to {decayed}, then {after}");
	assert!((after - (decayed + 5.0)).abs() < 1e-4, "{decayed} + 5 gave {after}");

	let Some((decayed, after)) = relation(VanillaFixes::default(), "vanilla_fixes_relation_off") else { return };
	eprintln!("fixes off: decayed to {decayed}, then {after}");
	assert_eq!(after, (decayed + 5.0).trunc(), "the original's truncation");
}

/// Ammo, armour parts and medicine set with fractions, saved and loaded.
fn stocks(fixes: VanillaFixes, test: &str) -> Option<String> {
	let (engine, _folder) = campaign(fixes, test)?;
	script(&engine, "pause", "::World.State.setPause(true);");
	script(&engine, "stocks", "local a = ::World.Assets.m; a.Ammo = 10.5; a.ArmorParts = 20.25; a.Medicine = 3.75;");
	save(&engine, "bb_probe_stocks");
	script(&engine, "spoil", "local a = ::World.Assets.m; a.Ammo = 0; a.ArmorParts = 0; a.Medicine = 0;");
	load(&engine, "bb_probe_stocks");
	// The stocks themselves: the getters floor them for the UI either way.
	Some(string(&engine, "::World.Assets.m.Ammo + \" \" + ::World.Assets.m.ArmorParts + \" \" + ::World.Assets.m.Medicine"))
}

#[test]
fn fractional_stocks_survive_a_save_and_load() {
	let Some(on) = stocks(VanillaFixes::all(), "vanilla_fixes_stocks_on") else { return };
	let Some(off) = stocks(VanillaFixes::default(), "vanilla_fixes_stocks_off") else { return };
	eprintln!("fixes on: {on}; off: {off}");
	assert_eq!(on, "10.5 20.25 3.75");
	assert_eq!(off, "10 20 3", "the original's truncation");
}

/// Every town's seeds set whole and below 2^24 (`(1000 i + 7, 1000 i + 9)`), saved as
/// `bb_probe_seeds_small`; then the first town's set above it (`big`), saved as
/// `bb_probe_seeds_big` and loaded. Answers the first town's seeds after the load and
/// both files.
fn seeds(fixes: VanillaFixes, test: &str, big: (f64, f64)) -> Option<(String, Vec<u8>, Vec<u8>)> {
	let (engine, folder) = campaign(fixes, test)?;
	script(&engine, "pause", "::World.State.setPause(true);");
	script(
		&engine,
		"seeds",
		"foreach (i, s in ::World.EntityManager.getSettlements()) { s.m.ShopSeed = 1000.0 * i + 7; s.m.RosterSeed = 1000.0 * i + 9; }",
	);
	save(&engine, "bb_probe_seeds_small");
	script(
		&engine,
		"big seeds",
		&format!("local s = ::World.EntityManager.getSettlements()[0]; s.m.ShopSeed = {:.1}; s.m.RosterSeed = {:.1}; ::__town <- s.getID();", big.0, big.1),
	);
	save(&engine, "bb_probe_seeds_big");
	load(&engine, "bb_probe_seeds_big");
	let back = string(
		&engine,
		"(function() { local s = ::World.getEntityByID(::__town); return typeof s.m.ShopSeed + \" \" + s.m.ShopSeed + \" \" + typeof s.m.RosterSeed + \" \" + s.m.RosterSeed; })()",
	);
	let read = |name: &str| std::fs::read(folder.0.join(format!("{name}.sav"))).unwrap_or_else(|e| panic!("{name}: {e}"));
	Some((back, read("bb_probe_seeds_small"), read("bb_probe_seeds_big")))
}

/// The save is the original's container, nothing after the fog.
fn is_the_originals(file: &[u8]) {
	assert!(file.starts_with(&[0xbb, 0, 2]), "the original's container");
	assert_ne!(&file[file.len() - 4..], b"BBME", "nothing after the fog");
	squirrel_bb::original_save_name(file).expect("reads as the original's");
}

#[test]
fn town_seeds_survive_a_save_and_load_whole() {
	// Above 2^24, and neither a multiple of the f32's step there.
	let big = (20_000_001.0, 123_456_789.0);
	let Some((on, on_small, on_big)) = seeds(VanillaFixes::all(), "vanilla_fixes_seeds_on", big) else { return };
	let Some((off, off_small, off_big)) = seeds(VanillaFixes::default(), "vanilla_fixes_seeds_off", big) else { return };
	eprintln!("fixes on: {on}; off: {off}");
	assert_eq!(on, "integer 20000001 integer 123456789");
	let f32_of = |v: f64| v as f32 as i64;
	assert_eq!(off, format!("integer {} integer {}", f32_of(big.0), f32_of(big.1)), "through an f32, as the original");
	assert_ne!(f32_of(big.0), 20_000_001);

	for file in [&on_small, &on_big, &off_small, &off_big] {
		is_the_originals(file);
	}
	// Whole seeds below 2^24: the fix changes nothing in the file.
	let same = squirrel_bb::compare_original_saves(&on_small, &off_small).expect("both read");
	assert!(same.is_empty(), "with and without the fix:\n{}", same.join("\n"));
	// Above: the seeds, nothing else.
	let differ = squirrel_bb::compare_original_saves(&on_big, &off_big).expect("both read");
	eprintln!("big seeds, on vs off: {differ:?}");
	assert_eq!(on_big.len(), off_big.len());
	// The header's times aside (two `i64`s after the magic, format and version).
	let at: Vec<usize> = (23..on_big.len()).filter(|&i| on_big[i] != off_big[i]).collect();
	assert!(!at.is_empty() && at.len() <= 8 && at[at.len() - 1] - at[0] < 8, "only the two seeds differ: bytes {at:?}");
}
