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

/// A step's cost with every terrain type's cost set, then with one entry before the
/// tile's type not a number: "type cost cost fatigue fatigue".
const COSTS: &str = r#"(function() {
	local nav = ::Tactical.getNavigator();
	local e = ::Tactical.TurnSequenceBar.getActiveEntity(), my = e.getTile(), to = null;
	for (local d = 0; d < 6 && to == null; d++)
		if (my.hasNextTile(d) && my.getNextTile(d).IsEmpty && my.getNextTile(d).Level == my.Level && my.getNextTile(d).Type > 0) to = my.getNextTile(d);
	local step = function( _hole )
	{
		local ap = [], fatigue = [];
		for (local i = 0; i < 16; i++) { ap.push(10 + i); fatigue.push(30 + i); }
		if (_hole != null) { ap[0] = _hole; fatigue[0] = _hole; }
		local s = nav.createSettings();
		s.ActionPointCosts = ap;
		s.FatigueCosts = fatigue;
		if (!nav.findPath(my, to, s, 0)) throw "no path to a neighbour";
		local k = nav.getCostForPath(e, s, 99, 99);
		nav.clearPath();
		return k.ActionPointsRequired + " " + k.FatigueRequired;
	};
	return to.Type + " " + step(null) + " " + step("two") + " " + step(false);
})()"#;

/// `ActionPointCosts` and `FatigueCosts` are read entry by entry: an entry that isn't a
/// number is that terrain type's alone. It once moved every later entry one type down.
#[test]
fn a_cost_entry_that_is_not_a_number_leaves_the_others_in_place() {
	let Some(engine) = battle(squirrel_bb::BattleMotion::Stepped) else { return };
	let got = player::eval_string(&engine, COSTS).unwrap().expect("the costs");
	let n: Vec<i64> = got.split(' ').map(|x| x.parse().unwrap()).collect();
	let ty = n[0];
	assert_eq!((n[1], n[2]), (10 + ty, 30 + ty), "a step onto terrain type {ty}, every entry a number");
	assert_eq!((n[3], n[4]), (10 + ty, 30 + ty), "the same with a string as entry 0");
	assert_eq!((n[5], n[6]), (10 + ty, 30 + ty), "the same with a bool as entry 0");
}

/// Find a path of any brother that passes another unit, and cut it back until it ends
/// on that unit's tile: `::__walker` and its steps (0: none found).
const PATH_ONTO_AN_ALLY: &str = r#"(function() {
	local nav = ::Tactical.getNavigator();
	foreach (e in ::Tactical.Entities.getInstancesOfFaction(::Const.Faction.Player))
	{
		local s = nav.createSettings();
		s.ActionPointCosts = e.getActionPointCosts();
		s.FatigueCosts = e.getFatigueCosts();
		s.FatigueCostFactor = ::Const.Movement.FatigueCostFactor;
		s.ActionPointCostPerLevel = e.getLevelActionPointCost();
		s.FatigueCostPerLevel = e.getLevelFatigueCost();
		s.AlliedFactions = e.getAlliedFactions();
		s.Faction = e.getFaction();
		s.IsPlayer = true;
		local my = e.getTile();
		for (local dx = -4; dx <= 4; dx++)
			for (local dy = -4; dy <= 4; dy++)
			{
				local x = my.SquareCoords.X + dx, y = my.SquareCoords.Y + dy;
				if (!::Tactical.isValidTileSquare(x, y)) continue;
				local to = ::Tactical.getTileSquare(x, y);
				if (!to.IsEmpty || !nav.findPath(my, to, s, 0)) continue;
				while (nav.NumPathWaypoints > 0)
				{
					// With points to spare, fewer tiles than steps: the last is taken.
					if (nav.getCostForPath(e, s, 9999, 9999).Tiles < nav.NumPathWaypoints)
					{
						::__walker <- e;
						return nav.NumPathWaypoints;
					}
					nav.popLastWaypoint();
				}
			}
	}
	nav.clearPath();
	return 0;
})()"#;

/// The units that don't hold the tile they stand on: "id@tile(holder) ...".
const DISPLACED: &str = r#"(function() {
	local s = "";
	foreach (u in ::Tactical.Entities.getAllInstancesAsArray())
	{
		if (!u.isPlacedOnMap()) continue;
		local holder = u.getTile().getEntity();
		if (holder == null || holder.getID() != u.getID()) s += u.getID() + "@" + u.getTile().ID + "(" + (holder == null ? "nobody" : holder.getID()) + ") ";
	}
	return s;
})()"#;

/// A path cut back to end on another unit's tile (`popLastWaypoint`,
/// `clipPathToDistance`) doesn't put the walker there: the tile is the other's, and the
/// walker once counted himself on it too. He stops a step short, that step's cost given
/// back, as he does when he can't pay for the step after a unit he is passing.
#[test]
fn a_path_ending_on_another_unit_stops_a_step_short() {
	let Some(engine) = battle(squirrel_bb::BattleMotion::Stepped) else { return };
	let steps = player::eval_i64(&engine, PATH_ONTO_AN_ALLY).unwrap().unwrap();
	assert!(steps > 0, "a path that passes another unit");
	engine.run_script("::__start <- ::__walker.getTile(); ::__ap <- ::__walker.getActionPoints();", "before").unwrap();
	for _ in 0..30 {
		let going = player::eval_i64(&engine, "::Tactical.getNavigator().travel(::__walker, ::__walker.getActionPoints(), ::__walker.getFatigueMax() - ::__walker.getFatigue()) ? 1 : 0").unwrap();
		if going != Some(1) {
			break;
		}
		harness::run_frame(&engine, 1000.0 / 60.0).unwrap();
	}
	assert_eq!(player::eval_i64(&engine, "::Tactical.getNavigator().IsTravelling ? 1 : 0").unwrap(), Some(0), "the move is over");
	assert_eq!(player::eval_string(&engine, DISPLACED).unwrap().as_deref(), Some(""), "every unit holds its own tile");
	let moved = player::eval_i64(&engine, "::__walker.getTile().ID != ::__start.ID ? 1 : 0").unwrap() == Some(1);
	let paid = player::eval_i64(&engine, "::__ap - ::__walker.getActionPoints()").unwrap().unwrap();
	assert_eq!(moved, steps > 1, "he walks the {steps} steps but the last");
	assert_eq!(paid > 0, moved, "and pays for the steps he walked alone ({paid} AP)");
}

/// A row of three empty tiles straight out from the acting brother, and two other
/// brothers: `::__walker`, `::__tiles` and `::__row` (1; 0: none found). The navigator
/// never finds a path through two allies in a row, but a path found before they stepped
/// onto it goes through them.
const ROW_FOR_TWO_ALLIES: &str = r#"(function() {
	local e = ::Tactical.TurnSequenceBar.getActiveEntity(), my = e.getTile();
	local others = ::Tactical.Entities.getInstancesOfFaction(::Const.Faction.Player).filter(@(_, b) b.getID() != e.getID());
	if (others.len() < 2) return 0;
	for (local d = 0; d < 6; d++)
	{
		local row = [], t = my;
		while (row.len() < 3 && t.hasNextTile(d) && t.getNextTile(d).IsEmpty && t.getNextTile(d).Level == my.Level)
		{
			t = t.getNextTile(d);
			row.push(t);
		}
		if (row.len() < 3) continue;
		::__walker <- e;
		::__row <- [others[0], others[1]];
		::__tiles <- row;
		return 1;
	}
	return 0;
})()"#;

/// The walker's straight path along the row (its steps), then cut back by one.
const STRAIGHT_PATH: &str = r#"(function() {
	local nav = ::Tactical.getNavigator(), e = ::__walker;
	local s = nav.createSettings();
	s.ActionPointCosts = e.getActionPointCosts();
	s.FatigueCosts = e.getFatigueCosts();
	s.FatigueCostFactor = ::Const.Movement.FatigueCostFactor;
	s.ActionPointCostPerLevel = e.getLevelActionPointCost();
	s.FatigueCostPerLevel = e.getLevelFatigueCost();
	s.AlliedFactions = e.getAlliedFactions();
	s.Faction = e.getFaction();
	s.IsPlayer = true;
	if (!nav.findPath(e.getTile(), ::__tiles[2], s, 0)) return 0;
	local steps = nav.NumPathWaypoints;
	nav.popLastWaypoint();
	return steps;
})()"#;

/// A path through two allies in a row, cut back to end on the second's tile: the walker
/// gives back both steps, the last first, so he ends on no ally's tile. He once gave
/// back the last only and stood on the first ally's.
#[test]
fn a_path_ending_on_two_allies_in_a_row_gives_both_steps_back() {
	let Some(engine) = battle(squirrel_bb::BattleMotion::Stepped) else { return };
	assert_eq!(player::eval_i64(&engine, ROW_FOR_TWO_ALLIES).unwrap(), Some(1), "a row of three empty tiles next to a brother");
	assert_eq!(player::eval_i64(&engine, STRAIGHT_PATH).unwrap(), Some(3), "the straight path along the row");
	for i in 0..2 {
		let went = player::eval_i64(&engine, &format!("::Tactical.getNavigator().teleport(::__row[{i}], ::__tiles[{i}], null, null, false, 100.0) ? 1 : 0")).unwrap();
		assert_eq!(went, Some(1), "ally {i} sent to the row");
		for _ in 0..600 {
			if player::eval_i64(&engine, "::Tactical.getNavigator().IsTravelling ? 1 : 0").unwrap() == Some(0) {
				break;
			}
			harness::run_frame(&engine, 1000.0 / 60.0).unwrap();
		}
		assert_eq!(player::eval_i64(&engine, &format!("::__tiles[{i}].getEntity() != null && ::__tiles[{i}].getEntity().getID() == ::__row[{i}].getID() ? 1 : 0")).unwrap(), Some(1), "ally {i} stands in the row");
	}
	assert_eq!(player::eval_i64(&engine, "::Tactical.getNavigator().NumPathWaypoints").unwrap(), Some(2), "the path ends on the second ally");
	engine.run_script("::__start <- ::__walker.getTile(); ::__ap <- ::__walker.getActionPoints();", "before").unwrap();
	for _ in 0..30 {
		let going = player::eval_i64(&engine, "::Tactical.getNavigator().travel(::__walker, ::__walker.getActionPoints(), ::__walker.getFatigueMax() - ::__walker.getFatigue()) ? 1 : 0").unwrap();
		if going != Some(1) {
			break;
		}
		harness::run_frame(&engine, 1000.0 / 60.0).unwrap();
	}
	assert_eq!(player::eval_i64(&engine, "::Tactical.getNavigator().IsTravelling ? 1 : 0").unwrap(), Some(0), "the move is over");
	assert_eq!(player::eval_string(&engine, DISPLACED).unwrap().as_deref(), Some(""), "every unit holds its own tile");
	assert_eq!(player::eval_i64(&engine, "::__walker.getTile().ID == ::__start.ID ? 1 : 0").unwrap(), Some(1), "he stays where he was");
	assert_eq!(player::eval_i64(&engine, "::__ap - ::__walker.getActionPoints()").unwrap(), Some(0), "both steps' cost given back");
}
