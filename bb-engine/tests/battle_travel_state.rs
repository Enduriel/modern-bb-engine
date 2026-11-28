//! A move in a battle lasts no longer than the battle or its unit. The navigator's move
//! (`travel`), its teleports and its path are the battle's: `Tactical.clearScene()` ends
//! them, and a unit that dies or is taken off the map takes its own move with it.
//!
//! They once outlived both. The scripts gate on `IsTravelling`: no AI agent evaluates,
//! the turn bar doesn't go on while the acting unit lives, and `findPath` answers false
//! for everyone. So a player who quit to the main menu while a unit was in the air (the
//! menu opens mid-move, and pauses the move) found the next battle of that run stuck at
//! its first turn; a teleport left behind stayed "travelling" the same way; and a unit
//! killed mid-move was moved on, dead, onto its destination tile.
//!
//! Paced as the windowed game paces a battle (`BattleMotion::Timed`), where a hop takes
//! many frames. Skips without the Steam install.

use std::path::Path;

use bb_engine::{harness, tactical_player as player};

const MENU: &str = "::RootState.get(\"MainMenuState\").m.MainMenuScreen";
const AT_MENU: &str = "::RootState.get(\"WorldState\") == null && ::RootState.get(\"MainMenuState\").m.MainMenuScreen.isVisible() && !::RootState.get(\"MainMenuState\").m.MainMenuScreen.isAnimating()";
const LOADED: &str = "::RootState.get(\"WorldState\") != null && (\"State\" in ::World) && ::World.State != null && ::World.State.getPlayer() != null && !::LoadingScreen.isVisible()";
const TRAVELLING: &str = "::Tactical.getNavigator().IsTravelling";

/// A scripted battle against bandit raiders, the company left to the test.
const SETUP: &str = r#"
::__autoplayPlayer = function() {};
::__offerBattle <- function()
{
	::World.State.m.IsAutosaving = false;
	local st = ::World.State.get();
	local p = st.getLocalCombatProperties(st.getPlayer().getPos(), true);
	p.Entities = [];
	p.Parties = [];
	p.TerrainTemplate = "tactical.plains";
	p.CombatID = "Player";
	::Const.World.Common.addUnitsToCombat(p.Entities, ::Const.World.Spawn.BanditRaiders, 60, ::World.FactionManager.getFactionOfType(::Const.FactionType.Bandits).getID());
	st.startScriptedCombat(p, true, true, true);
};
foreach (s in [::Settings.getGameplaySettings(), ::Settings.getTempGameplaySettings()]) s.FasterPlayerMovement = false;
"#;

/// An empty tile two steps from the acting unit, on its level, over an empty one: "x y".
const TARGET: &str = r#"(function() {
	local e = ::Tactical.TurnSequenceBar.getActiveEntity(), my = e.getTile();
	for (local d = 0; d < 6; d++)
	{
		if (!my.hasNextTile(d)) continue;
		local a = my.getNextTile(d);
		if (!a.IsEmpty || a.Level != my.Level) continue;
		for (local d2 = 0; d2 < 6; d2++)
		{
			if (!a.hasNextTile(d2)) continue;
			local b = a.getNextTile(d2);
			if (b.IsEmpty && b.Level == my.Level && b.getDistanceTo(my) == 2) return b.SquareCoords.X + " " + b.SquareCoords.Y;
		}
	}
	return "";
})()"#;

/// Start a teleport of a brother who isn't acting to an empty tile next to him, as a
/// knock back does: `::__tp`, `::__tpDest`, and what `onDone` was handed in `::__tpDone`.
/// Whether it went.
const TELEPORT: &str = r#"(function() {
	local active = ::Tactical.TurnSequenceBar.getActiveEntity();
	::__tp <- null;
	::__tpDone <- [];
	foreach (b in ::Tactical.Entities.getInstancesOfFaction(::Const.Faction.Player))
	{
		if (b.getID() == active.getID()) continue;
		local t = b.getTile();
		for (local d = 0; d < 6 && ::__tp == null; d++)
		{
			if (!t.hasNextTile(d) || !t.getNextTile(d).IsEmpty || t.getNextTile(d).Level != t.Level) continue;
			::__tp = b;
			::__tpDest <- t.getNextTile(d);
		}
		if (::__tp != null) break;
	}
	return ::Tactical.getNavigator().teleport(::__tp, ::__tpDest, function( _e, _tag ) { ::__tpDone.push(_tag); }, "tag", false, 1.0);
})()"#;

fn frames(engine: &harness::GameEngine, n: u32) {
	for i in 0..n {
		harness::run_frame(engine, 1000.0 / 60.0).unwrap_or_else(|e| panic!("frame {i}: {e}"));
	}
}

fn is(engine: &harness::GameEngine, cond: &str) -> bool {
	player::eval_i64(engine, &format!("({cond}) ? 1 : 0")).unwrap() == Some(1)
}

fn until(engine: &harness::GameEngine, max: u32, what: &str, cond: &str) {
	for _ in 0..max {
		if is(engine, cond) {
			return;
		}
		frames(engine, 1);
	}
	panic!("{what}: still not true after {max} frames: {cond}");
}

/// The game at its main menu, battles paced over time; `None` (skipped) without the
/// Steam install.
fn at_menu() -> Option<harness::GameEngine> {
	let dir = Path::new(harness::STEAM_DATA_DIR);
	if !dir.exists() {
		bb_engine::harness::skip(format!("{} not present", dir.display()));
		return None;
	}
	let mut engine = harness::open_install_with(dir, |c| c.battle_motion = squirrel_bb::BattleMotion::Timed).expect("open install");
	engine.vm_mut().install_standard_error_handlers();
	harness::boot_menu(&engine).expect("boot the menu");
	harness::install_autoplay(&engine).expect("autoplay");
	until(&engine, 600, "the main menu", AT_MENU);
	Some(engine)
}

/// A new campaign through the menu, as a player starts one, and into a battle: its
/// first frame.
fn into_battle(engine: &harness::GameEngine, n: u32) {
	engine.run_script(&format!("{MENU}.getMainMenuModule().onNewCampaignButtonPressed();"), "new campaign").unwrap();
	frames(engine, 1);
	engine
		.run_script(
			&format!(
				"{MENU}.getNewCampaignMenuModule().onStartButtonPressed({{
					companyName = \"Company {n}\", banner = \"banner_04\",
					combatDifficulty = 1, economicDifficulty = 1, budgetDifficulty = 1,
					ironman = false, explorationDifficulty = false,
					lateGameCrisis = ::Const.World.GreaterEvilType.Random, permanentDestruction = false,
					seed = \"rust-engine-test\", origin = \"scenario.early_access\"
				}});"
			),
			"start",
		)
		.unwrap();
	until(engine, 600, "the campaign loading", LOADED);
	engine.run_script(SETUP, "setup").expect("setup");
	frames(engine, 120);
	engine.run_script("::__autoplayEngage = true; ::__offerBattle();", "engage").expect("engage");
	until(engine, 3_000, "the battle starting", "(\"State\" in ::Tactical) && ::Tactical.State != null && ::Tactical.TurnSequenceBar != null");
}

/// Whether a brother's turn comes (within 50 s of frames).
fn a_brothers_turn(engine: &harness::GameEngine) -> bool {
	for _ in 0..3_000 {
		if player::ready(engine).unwrap() {
			return true;
		}
		frames(engine, 1);
	}
	false
}

/// The first battle of the run, at a brother's turn.
fn battle() -> Option<harness::GameEngine> {
	let engine = at_menu()?;
	into_battle(&engine, 1);
	assert!(a_brothers_turn(&engine), "a brother's turn");
	Some(engine)
}

/// Send the acting brother (`::__mover` from here on) two tiles away and leave him in the
/// air, early in his lift-off. The destination's square.
fn set_off(engine: &harness::GameEngine) -> (i64, i64) {
	let target = player::eval_string(engine, TARGET).unwrap().unwrap();
	let target: Vec<i64> = target.split(' ').map(|x| x.parse().expect("an empty tile two steps away")).collect();
	engine.run_script("::__mover <- ::Tactical.TurnSequenceBar.getActiveEntity(); ::__from <- ::__mover.getTile();", "mover").unwrap();
	assert!(player::move_to(engine, target[0], target[1]).unwrap(), "set off to {target:?}");
	// He sets off once his agent lets the player's input through.
	until(engine, 120, "setting off", "::Tactical.getNavigator().isTravelling(::__mover)");
	frames(engine, 1);
	assert!(is(engine, TRAVELLING) && is(engine, "::Tactical.getNavigator().isTravelling(::__mover)"), "in the air");
	(target[0], target[1])
}

/// Quit the battle to the main menu as a player does: Escape opens the menu (pausing the
/// battle), Quit, then OK in the dialog.
fn quit_to_menu(engine: &harness::GameEngine) {
	engine.run_script("::Tactical.State.toggleMenuScreen();", "escape").unwrap();
	until(engine, 600, "the battle's menu", "::Tactical.State.m.TacticalMenuScreen.isVisible() && !::Tactical.State.m.TacticalMenuScreen.isAnimating()");
	engine.run_script("::Tactical.State.main_menu_module_onQuitPressed();", "quit").unwrap();
	until(engine, 600, "the quit dialog", "::DialogScreen.isVisible() && !::DialogScreen.isAnimating()");
	engine.run_script("::DialogScreen.onOkPressed();", "ok").unwrap();
	until(engine, 1_200, "back at the menu", AT_MENU);
}

/// The next battle of the run starts with no move of the last one, and plays: a
/// brother's turn comes, and he walks where he is sent.
fn the_next_battle_plays(engine: &harness::GameEngine) {
	assert!(!is(engine, TRAVELLING), "at the menu: a move of the battle is still under way");
	assert!(!is(engine, "::Tactical.getNavigator().HasValidPath"), "at the menu: the battle's path is still there");
	into_battle(engine, 2);
	let ready = a_brothers_turn(engine);
	assert!(!is(engine, TRAVELLING), "the next battle: a move of the battle before is still under way (a brother's turn came: {ready})");
	assert!(ready, "the next battle: a brother's turn");
	let (x, y) = set_off(engine);
	until(engine, 600, "landed", &format!("!{TRAVELLING}"));
	assert!(is(engine, &format!("::__mover.getTile().ID == ::Tactical.getTileSquare({x}, {y}).ID")), "on his destination");
}

#[test]
fn quitting_mid_move_leaves_the_next_battle_playable() {
	let Some(engine) = battle() else { return };
	set_off(&engine);
	quit_to_menu(&engine);
	the_next_battle_plays(&engine);
}

#[test]
fn quitting_mid_teleport_leaves_the_next_battle_playable() {
	let Some(engine) = battle() else { return };
	assert!(is(&engine, TELEPORT), "the teleport went");
	frames(&engine, 2);
	assert!(is(&engine, "::Tactical.getNavigator().isTravelling(::__tp)"), "in the air");
	quit_to_menu(&engine);
	the_next_battle_plays(&engine);
}

#[test]
fn a_unit_killed_mid_move_ends_its_move() {
	let Some(engine) = battle() else { return };
	let (x, y) = set_off(&engine);
	engine.run_script("::__mover.kill();", "kill").unwrap();
	assert!(!is(&engine, TRAVELLING), "his move ended with him");
	assert!(!is(&engine, "::Tactical.getNavigator().HasValidPath"), "and its path");
	// The battle goes on: the next brother's turn comes, and nobody took the dead one's
	// destination.
	let mut ready = false;
	for _ in 0..3_000 {
		frames(&engine, 1);
		if player::ready(&engine).unwrap() {
			ready = true;
			break;
		}
	}
	assert!(!is(&engine, TRAVELLING), "nothing is moving");
	assert!(ready, "the next brother's turn");
	assert!(is(&engine, &format!("::Tactical.getTileSquare({x}, {y}).IsEmpty")), "his destination stays empty");
}

#[test]
fn a_unit_killed_mid_teleport_ends_its_teleport() {
	let Some(engine) = battle() else { return };
	assert!(is(&engine, TELEPORT), "the teleport went");
	frames(&engine, 2);
	engine.run_script("::__tp.kill();", "kill").unwrap();
	assert!(!is(&engine, TRAVELLING), "his teleport ended with him");
	frames(&engine, 120);
	assert!(!is(&engine, TRAVELLING), "nothing is moving");
	assert!(is(&engine, "::__tpDest.IsEmpty"), "his destination stays empty");
	assert!(player::ready(&engine).unwrap(), "the acting brother can go on");
}

/// A unit a script takes off the map mid-flight (`removeFromMap()`) and puts back later
/// stands on its tile again, not in the air.
#[test]
fn a_unit_taken_off_the_map_mid_flight_lands() {
	let Some(engine) = battle() else { return };
	set_off(&engine);
	let id = player::eval_i64(&engine, "::__mover.getID()").unwrap().unwrap();
	let flying = |engine: &harness::GameEngine| engine.tactical_scene().entities.iter().find(|e| e.id == id).map(|e| e.flying);
	for _ in 0..60 {
		if flying(&engine) == Some(true) {
			break;
		}
		frames(&engine, 1);
	}
	assert_eq!(flying(&engine), Some(true), "flying");
	engine.run_script("::__mover.removeFromMap();", "remove").unwrap();
	assert!(!is(&engine, TRAVELLING), "his move ended as he left");
	engine.run_script("::Tactical.addEntityToMap(::__mover, ::__from.Coords.X, ::__from.Coords.Y);", "back").unwrap();
	frames(&engine, 1);
	assert_eq!(flying(&engine), Some(false), "back on a tile, not in the air");
	assert!(is(&engine, "::__mover.getTile().ID == ::__from.ID && ::__mover.getPos().X == ::__from.Pos.X && ::__mover.getPos().Y == ::__from.Pos.Y"), "on the tile he was put on");
}
