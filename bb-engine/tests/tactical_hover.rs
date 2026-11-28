//! The tile the battle marks as under the player's mouse (the original's hover hex): the
//! one a click there picks, while the window has the keyboard, the pointer isn't over the
//! UI, and the tile is discovered. Only the host's pointer moves it: a script setting the
//! cursor's position doesn't, as the original reads the mouse.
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

/// The first tile, row by row, the player has (`true`) or hasn't discovered, on the
/// camera's level or below: "x y".
fn first_tile(discovered: bool) -> String {
	format!(
		r#"(function() {{
	local size = ::Tactical.getMapSize();
	for (local y = 0; y < size.Y; y++)
		for (local x = 0; x < size.X; x++)
		{{
			local t = ::Tactical.getTileSquare(x, y);
			if (t.IsDiscovered == {discovered} && t.Level <= ::Tactical.getCamera().Level) return x + " " + y;
		}}
	return "";
}})()"#
	)
}

fn xy(s: &str) -> (i64, i64) {
	let v: Vec<i64> = s.split(' ').map(|x| x.parse().unwrap()).collect();
	(v[0], v[1])
}

#[test]
fn the_hovered_tile_is_the_one_under_the_hosts_pointer() {
	let dir = Path::new(harness::STEAM_DATA_DIR);
	if !dir.exists() {
		bb_engine::harness::skip(format!("{} not present", dir.display()));
		return;
	}
	let engine = harness::open_install(dir).expect("open install");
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
	let w = player::eval_i64(&engine, "::Settings.getVideoMode().Width").unwrap().unwrap();
	let h = player::eval_i64(&engine, "::Settings.getVideoMode().Height").unwrap().unwrap();
	let (cx, cy) = (w / 2, h / 2);
	// The camera on square `(x, y)`; the tile drawn at the screen's centre is then it.
	let look_at = |(x, y): (i64, i64)| {
		engine
			.run_script(&format!("::Tactical.getCamera().setPos(::Tactical.getTileSquare({x}, {y}).Pos);"), "camera")
			.unwrap();
	};
	let hovered = || {
		let scene = engine.tactical_scene();
		scene.hover.map(|i| (scene.tiles[i].col, scene.tiles[i].row))
	};

	let seen = xy(&player::eval_string(&engine, &first_tile(true)).unwrap().unwrap());
	look_at(seen);
	assert_eq!(hovered(), None, "the pointer hasn't moved yet");
	engine.ui().set_cursor(cx, cy, false);
	assert_eq!(hovered(), Some(seen), "the tile under the pointer");
	let pick = format!(
		"(function() {{ local t = ::Tactical.getTile(::Tactical.screenToTile({cx}, {cy})); return t.SquareCoords.X + \" \" + t.SquareCoords.Y; }})()"
	);
	let picked = xy(&player::eval_string(&engine, &pick).unwrap().unwrap());
	assert_eq!(Some(picked), hovered(), "the tile a click there picks");

	engine.ui().set_cursor(cx, cy, true);
	assert_eq!(hovered(), None, "over the UI");
	engine.ui().set_cursor(cx, cy, false);
	engine.keyboard_focus(false);
	assert_eq!(hovered(), None, "the window lacks the keyboard");
	engine.keyboard_focus(true);
	assert_eq!(hovered(), Some(seen), "and has it back");

	// A script moving the cursor moves no hover.
	engine.run_script("::UI.setCursorPosition(0, 0);", "cursor").unwrap();
	assert_eq!(hovered(), Some(seen), "scripts don't move the pointer");

	// A tile the player hasn't discovered is never marked.
	let unseen = xy(&player::eval_string(&engine, &first_tile(false)).unwrap().unwrap());
	look_at(unseen);
	engine.ui().set_cursor(cx, cy, false);
	assert_eq!(hovered(), None, "undiscovered {unseen:?}");
}
