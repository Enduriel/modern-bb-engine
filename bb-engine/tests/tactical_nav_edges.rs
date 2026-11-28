//! The battle navigator at the edges of what scripts hand it: values vanilla never
//! passes, which a mod may. Each in a battle from a new campaign, at a brother's turn.
//!
//! Skips without the Steam install.

use std::path::Path;

use bb_engine::{harness, tactical_player as player};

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
"#;

/// A battle at a brother's turn, its moves paced as `motion` says; `None` (skipped)
/// without the Steam install.
fn battle(motion: squirrel_bb::BattleMotion) -> Option<harness::GameEngine> {
	let dir = Path::new(harness::STEAM_DATA_DIR);
	if !dir.exists() {
		bb_engine::harness::skip(format!("{} not present", dir.display()));
		return None;
	}
	let engine = harness::open_install_with(dir, |c| c.battle_motion = motion).expect("open install");
	harness::boot_menu(&engine).expect("boot the menu");
	harness::prepare_new_campaign(&engine, "rust-engine-test").expect("prepare the campaign");
	harness::start_new_campaign(&engine).expect("startNewCampaign");
	harness::install_autoplay(&engine).expect("autoplay");
	engine.run_script(SETUP, "setup").expect("setup");
	for _ in 0..120 {
		harness::run_frame(&engine, 1000.0 / 60.0).unwrap();
	}
	engine.run_script("::__autoplayEngage = true; ::__offerBattle();", "engage").expect("engage");
	let mut ready = false;
	for _ in 0..6_000 {
		harness::run_frame(&engine, 1000.0 / 60.0).unwrap();
		if player::ready(&engine).unwrap() {
			ready = true;
			break;
		}
	}
	assert!(ready, "a brother's turn");
	Some(engine)
}

/// Teleport the acting brother to an empty tile next to him at `speed`; whether it
/// went. Leaves `::__bro` and `::__dest`.
fn teleport(engine: &harness::GameEngine, speed: &str) -> bool {
	let went = player::eval_i64(
		engine,
		&format!(
			r#"(function() {{
				::__bro <- ::Tactical.TurnSequenceBar.getActiveEntity();
				::__dest <- null;
				local t = ::__bro.getTile();
				for (local d = 0; d < 6 && ::__dest == null; d++)
					if (t.hasNextTile(d) && t.getNextTile(d).IsEmpty && t.getNextTile(d).Level == t.Level) ::__dest = t.getNextTile(d);
				::__landed <- 0;
				return ::Tactical.getNavigator().teleport(::__bro, ::__dest, function( _e, _tag ) {{ ::__landed++; }}, null, false, {speed}) ? 1 : 0;
			}})()"#
		),
	)
	.unwrap();
	went == Some(1)
}

/// A teleport's speed divides its times; a negative one makes them negative, so the unit
/// never leaves its lift-off, as in the original (probed: it never lands there either).
#[test]
fn a_teleport_at_a_negative_speed_never_lands() {
	let Some(engine) = battle(squirrel_bb::BattleMotion::Timed) else { return };
	assert!(teleport(&engine, "-1.0"), "the teleport went");
	for _ in 0..600 {
		harness::run_frame(&engine, 1000.0 / 60.0).unwrap();
	}
	assert_eq!(player::eval_i64(&engine, "::Tactical.getNavigator().IsTravelling ? 1 : 0").unwrap(), Some(1), "still travelling after 10 s");
	assert_eq!(player::eval_i64(&engine, "::__landed").unwrap(), Some(0), "onDone never ran");
}
