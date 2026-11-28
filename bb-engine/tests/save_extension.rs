//! Campaigns save in the original's format by default, with this engine's extension
//! after the fog of war. A section's owner gets its bytes back on
//! load, or `None` from a save without them (as after the original saved the campaign
//! again: it drops the extension). A section nothing here owns rides along unchanged to
//! the next save. A campaign with no sections is the original's save, nothing after the
//! fog.
//!
//! Skips without the Steam install.

use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::rc::Rc;

use bb_engine::harness;
use squirrel::SQVM;
use squirrel_bb::ExtensionSection;

/// A folder of its own for the test's saves, removed again by `Drop`.
struct Folder(PathBuf);

impl Drop for Folder {
	fn drop(&mut self) {
		let _ = std::fs::remove_dir_all(&self.0);
	}
}

/// A section that saves fixed bytes and records what each load handed it.
struct Recorder {
	bytes: Option<Vec<u8>>,
	loads: RefCell<Vec<Option<Vec<u8>>>>,
}

impl ExtensionSection for Recorder {
	fn name(&self) -> &str {
		"test.recorder"
	}

	fn save(&self, _: &SQVM) -> Result<Option<Vec<u8>>, String> {
		Ok(self.bytes.clone())
	}

	fn load(&self, _: &SQVM, bytes: Option<&[u8]>) -> Result<(), String> {
		self.loads.borrow_mut().push(bytes.map(<[u8]>::to_vec));
		Ok(())
	}
}

/// The extension holding `sections`, written out by hand from the documented layout.
fn extension(sections: &[(&str, &[u8])]) -> Vec<u8> {
	let mut out = b"BBME".to_vec();
	out.extend_from_slice(&1u32.to_le_bytes());
	out.extend_from_slice(&(sections.len() as u32).to_le_bytes());
	let index: usize = sections.iter().map(|(n, _)| 2 + n.len() + 16).sum();
	let mut offset = (12 + index) as u64;
	for (name, bytes) in sections {
		out.extend_from_slice(&(name.len() as u16).to_le_bytes());
		out.extend_from_slice(name.as_bytes());
		out.extend_from_slice(&offset.to_le_bytes());
		out.extend_from_slice(&(bytes.len() as u64).to_le_bytes());
		offset += bytes.len() as u64;
	}
	for (_, bytes) in sections {
		out.extend_from_slice(bytes);
	}
	let len = out.len() as u64;
	out.extend_from_slice(&len.to_le_bytes());
	out.extend_from_slice(b"BBME");
	out
}

fn load(engine: &harness::GameEngine, name: &str) {
	engine
		.run_script(&format!("::World.State.m.CampaignLoadTime = -100.0; ::World.State.loadCampaign(\"{name}\");"), "load")
		.unwrap_or_else(|e| panic!("load {name}: {e}"));
}

#[test]
fn the_extension_rides_after_the_fog_and_survives_its_absence() {
	if !Path::new(harness::STEAM_DATA_DIR).exists() {
		bb_engine::harness::skip("no Steam install");
		return;
	}
	let folder = Folder(std::env::temp_dir().join(format!("bb-save-extension-{}", std::process::id())));
	let _ = std::fs::remove_dir_all(&folder.0);
	let file = |name: &str| folder.0.join(format!("{name}.sav"));

	let engine = harness::open_install(Path::new(harness::STEAM_DATA_DIR)).expect("open install");
	engine.saves().set_directory(folder.0.clone());
	harness::boot_menu(&engine).expect("boot the menu");
	harness::prepare_new_campaign(&engine, "rust-engine-test").expect("prepare the campaign");
	harness::start_new_campaign(&engine).expect("startNewCampaign");
	engine.run_script("::World.State.setPause(true);", "pause").expect("pause");

	// No sections: the original's save as it is.
	engine.run_script("::World.State.saveCampaign(\"bb_probe_plain\");", "save").expect("save");
	let plain = std::fs::read(file("bb_probe_plain")).expect("plain save");
	assert!(plain.starts_with(&[0xbb, 0, 2]), "the original's container by default");
	assert_ne!(&plain[plain.len() - 4..], b"BBME", "nothing after the fog");

	let recorder = Rc::new(Recorder {
		bytes: Some(b"recorded state".to_vec()),
		loads: RefCell::default(),
	});
	engine.saves().add_extension_section(recorder.clone());
	engine.run_script("::World.State.saveCampaign(\"bb_probe_ext\");", "save").expect("save");
	let ext = std::fs::read(file("bb_probe_ext")).expect("ext save");
	let tail = extension(&[("test.recorder", b"recorded state")]);
	assert!(ext.ends_with(&tail), "the extension, as documented, ends the file");
	// Before it, the fog of war ends the body, as in the plain save (0xbb, the length,
	// the 2048 x 2048 mask, `false`).
	let fog = 1 + 4 + 2048 * 2048 + 1;
	let body = &ext[..ext.len() - tail.len()];
	assert_eq!(body[body.len() - fog..], plain[plain.len() - fog..], "the fog ends the body");

	load(&engine, "bb_probe_ext");
	assert_eq!(recorder.loads.borrow().last(), Some(&Some(b"recorded state".to_vec())), "the section's bytes back");
	load(&engine, "bb_probe_plain");
	assert_eq!(recorder.loads.borrow().last(), Some(&None), "a save without the section: None");

	// A section nothing here owns (another mod's), next to ours: kept to the next save.
	let mut foreign = ext[..ext.len() - tail.len()].to_vec();
	foreign.extend_from_slice(&extension(&[("other.mod", &[1, 2, 3]), ("test.recorder", b"old")]));
	std::fs::write(file("bb_probe_foreign"), &foreign).expect("write");
	load(&engine, "bb_probe_foreign");
	assert_eq!(recorder.loads.borrow().last(), Some(&Some(b"old".to_vec())));
	engine.run_script("::World.State.saveCampaign(\"bb_probe_again\");", "save").expect("save");
	let again = std::fs::read(file("bb_probe_again")).expect("again save");
	assert!(
		again.ends_with(&extension(&[("other.mod", &[1, 2, 3]), ("test.recorder", b"recorded state")])),
		"the foreign section is written back; ours is saved anew"
	);

	// Bytes after the fog that aren't an extension: the original loads such a save, and
	// so does this engine (the bytes are ignored).
	let mut junk = plain.clone();
	junk.extend_from_slice(&[0x5a; 1000]);
	std::fs::write(file("bb_probe_junk"), &junk).expect("write");
	load(&engine, "bb_probe_junk");
	assert_eq!(recorder.loads.borrow().last(), Some(&None));
}

const MENU: &str = "::RootState.get(\"MainMenuState\").m.MainMenuScreen";
const AT_MENU: &str = "::RootState.get(\"WorldState\") == null && ::RootState.get(\"MainMenuState\").m.MainMenuScreen.isVisible() && !::RootState.get(\"MainMenuState\").m.MainMenuScreen.isAnimating()";
const LOADED: &str = "::RootState.get(\"WorldState\") != null && (\"State\" in ::World) && ::World.State != null && ::World.State.getPlayer() != null && !::LoadingScreen.isVisible()";

fn until(engine: &harness::GameEngine, what: &str, cond: &str) {
	for _ in 0..600 {
		if bb_engine::tactical_player::eval_i64(engine, &format!("({cond}) ? 1 : 0")).unwrap() == Some(1) {
			return;
		}
		harness::run_frame(engine, 1000.0 / 60.0).unwrap();
	}
	panic!("{what}: still not true after 600 frames: {cond}");
}

/// A campaign through the menu, as a player starts one.
fn start(engine: &harness::GameEngine, company: &str) {
	engine.run_script(&format!("{MENU}.getMainMenuModule().onNewCampaignButtonPressed();"), "new campaign").unwrap();
	harness::run_frame(engine, 1000.0 / 60.0).unwrap();
	engine
		.run_script(
			&format!(
				"{MENU}.getNewCampaignMenuModule().onStartButtonPressed({{
					companyName = \"{company}\", banner = \"banner_04\",
					combatDifficulty = 1, economicDifficulty = 1, budgetDifficulty = 1,
					ironman = false, explorationDifficulty = false,
					lateGameCrisis = ::Const.World.GreaterEvilType.Random, permanentDestruction = false,
					seed = \"rust-engine-test\", origin = \"scenario.early_access\"
				}});"
			),
			"start",
		)
		.unwrap();
	until(engine, "the campaign loading", LOADED);
	engine.run_script("::World.State.setPause(true);", "pause").expect("pause");
}

fn quit(engine: &harness::GameEngine) {
	engine.run_script("::World.State.exitGame();", "quit to the menu").unwrap();
	until(engine, "back at the menu", AT_MENU);
}

/// A section nothing here owns belongs to the campaign it was loaded with: it is
/// written back into that campaign's saves, and into no other campaign's. It once
/// stayed for the rest of the run, in every save made after the load.
#[test]
fn a_kept_section_stays_with_its_campaign() {
	if !Path::new(harness::STEAM_DATA_DIR).exists() {
		bb_engine::harness::skip("no Steam install");
		return;
	}
	let folder = Folder(std::env::temp_dir().join(format!("bb-save-extension-kept-{}", std::process::id())));
	let _ = std::fs::remove_dir_all(&folder.0);
	let file = |name: &str| folder.0.join(format!("{name}.sav"));
	let foreign_tail = extension(&[("other.mod", &[1, 2, 3])]);

	let mut engine = harness::open_install(Path::new(harness::STEAM_DATA_DIR)).expect("open install");
	engine.vm_mut().install_standard_error_handlers();
	engine.saves().set_directory(folder.0.clone());
	harness::boot_menu(&engine).expect("boot the menu");
	harness::install_autoplay(&engine).expect("autoplay");
	until(&engine, "the main menu", AT_MENU);

	// Campaign A, saved by a build with another mod's section.
	start(&engine, "Company A");
	engine.run_script("::World.State.saveCampaign(\"bb_probe_a\");", "save").expect("save");
	let plain = std::fs::read(file("bb_probe_a")).expect("A's save");
	assert_ne!(&plain[plain.len() - 4..], b"BBME", "nothing after the fog");
	let mut foreign = plain.clone();
	foreign.extend_from_slice(&foreign_tail);
	std::fs::write(file("bb_probe_a_foreign"), &foreign).expect("write");
	load(&engine, "bb_probe_a_foreign");
	engine.run_script("::World.State.saveCampaign(\"bb_probe_a_again\");", "save").expect("save");
	assert!(std::fs::read(file("bb_probe_a_again")).expect("A again").ends_with(&foreign_tail), "A keeps its section");

	// A load that fails after the world was cleared leaves no campaign, and none of the
	// last one's sections (the file: the start of A's save, cut inside its map).
	let mut broken = plain[..4096].to_vec();
	broken.extend_from_slice(&foreign_tail);
	std::fs::write(file("bb_probe_broken"), &broken).expect("write");
	assert!(engine.run_script("::World.load(\"bb_probe_broken\");", "load").is_err(), "the broken save loaded");
	engine.run_script("::World.save(\"bb_probe_after_broken\", null);", "save").expect("save");
	let after = std::fs::read(file("bb_probe_after_broken")).expect("the save after the failed load");
	assert_ne!(&after[after.len() - 4..], b"BBME", "a save after a failed load carries campaign A's section");

	// Campaign B, started after A was loaded with its section: B's saves have none.
	load(&engine, "bb_probe_a_foreign");
	quit(&engine);
	start(&engine, "Company B");
	engine.run_script("::World.State.saveCampaign(\"bb_probe_b\");", "save").expect("save");
	let b = std::fs::read(file("bb_probe_b")).expect("B's save");
	assert_ne!(&b[b.len() - 4..], b"BBME", "campaign B's save carries campaign A's section");
}

/// A section whose save panics while `panics` is set, and whose load panics while
/// `load_panics` is; it counts the loads it saw through.
struct Faulty {
	panics: Cell<bool>,
	load_panics: Cell<bool>,
	loads: Cell<u32>,
}

impl ExtensionSection for Faulty {
	fn name(&self) -> &str {
		"test.faulty"
	}

	fn save(&self, _: &SQVM) -> Result<Option<Vec<u8>>, String> {
		assert!(!self.panics.get(), "the section can't be saved");
		Ok(None)
	}

	fn load(&self, _: &SQVM, _: Option<&[u8]>) -> Result<(), String> {
		assert!(!self.load_panics.get(), "the section can't be loaded");
		self.loads.set(self.loads.get() + 1);
		Ok(())
	}
}

/// A save that panics half way is that save's error, raised in the script that asked for
/// it. It no longer counts as running: the next save is made.
#[test]
fn a_save_that_panicked_does_not_stop_the_next() {
	if !Path::new(harness::STEAM_DATA_DIR).exists() {
		bb_engine::harness::skip("no Steam install");
		return;
	}
	let folder = Folder(std::env::temp_dir().join(format!("bb-save-panic-{}", std::process::id())));
	let _ = std::fs::remove_dir_all(&folder.0);

	let engine = harness::open_install(Path::new(harness::STEAM_DATA_DIR)).expect("open install");
	engine.saves().set_directory(folder.0.clone());
	harness::boot_menu(&engine).expect("boot the menu");
	harness::prepare_new_campaign(&engine, "rust-engine-test").expect("prepare the campaign");
	harness::start_new_campaign(&engine).expect("startNewCampaign");
	engine.run_script("::World.State.setPause(true);", "pause").expect("pause");

	let faulty = Rc::new(Faulty { panics: Cell::new(true), load_panics: Cell::new(false), loads: Cell::new(0) });
	engine.saves().add_extension_section(faulty.clone());
	let error = engine.run_script("::World.save(\"bb_probe_panicked\", null);", "save").expect_err("the save fails");
	assert!(error.to_string().contains("the section can't be saved"), "{error}");
	assert!(!folder.0.join("bb_probe_panicked.sav").exists());

	faulty.panics.set(false);
	engine.run_script("::World.save(\"bb_probe_after\", null);", "save").expect("save");
	assert!(folder.0.join("bb_probe_after.sav").exists(), "the next save was made");
}

/// The same for a load: one that panics half way is that load's error, and the next load
/// is made.
#[test]
fn a_load_that_panicked_does_not_stop_the_next() {
	if !Path::new(harness::STEAM_DATA_DIR).exists() {
		bb_engine::harness::skip("no Steam install");
		return;
	}
	let folder = Folder(std::env::temp_dir().join(format!("bb-load-panic-{}", std::process::id())));
	let _ = std::fs::remove_dir_all(&folder.0);

	let engine = harness::open_install(Path::new(harness::STEAM_DATA_DIR)).expect("open install");
	engine.saves().set_directory(folder.0.clone());
	harness::boot_menu(&engine).expect("boot the menu");
	harness::prepare_new_campaign(&engine, "rust-engine-test").expect("prepare the campaign");
	harness::start_new_campaign(&engine).expect("startNewCampaign");
	engine.run_script("::World.State.setPause(true);", "pause").expect("pause");

	let faulty = Rc::new(Faulty { panics: Cell::new(false), load_panics: Cell::new(true), loads: Cell::new(0) });
	engine.saves().add_extension_section(faulty.clone());
	engine.run_script("::World.State.saveCampaign(\"bb_probe_load\");", "save").expect("save");
	let error = engine
		.run_script("::World.State.m.CampaignLoadTime = -100.0; ::World.State.loadCampaign(\"bb_probe_load\");", "load")
		.expect_err("the load fails");
	assert!(error.to_string().contains("the section can't be loaded"), "{error}");
	assert_eq!(faulty.loads.get(), 0);

	faulty.load_panics.set(false);
	load(&engine, "bb_probe_load");
	assert_eq!(faulty.loads.get(), 1, "the next load was made");
}
