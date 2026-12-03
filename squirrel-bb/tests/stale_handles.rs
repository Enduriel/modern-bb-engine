//! Script-held handles into a map (a battle tile, a world tile, a path) that outlive the
//! map: after the scene is cleared, resized or loaded, every native given one raises an
//! error saying its map no longer exists, never reads past the new map's end (a panic) or
//! names the new map's tile at the same index. Handles got after it work as before.

use squirrel_bb::{Engine, LoadedScript, ScriptSource};

struct Empty;
impl ScriptSource for Empty {
	fn load(&self, _path: &str) -> Option<LoadedScript> {
		None
	}
	fn list_prefix(&self, _prefix: &str) -> Option<Vec<String>> {
		None
	}
}

/// An engine with `err(f)` (the error `f` raises, or null) and `stale(f)` (whether that
/// error is the stale-handle one) defined.
fn engine() -> Engine<Empty> {
	let mut engine = Engine::new(Empty);
	engine.vm_mut().set_print_handler(|_| {});
	engine
		.run_script(
			r#"
			::err <- function( _f ) { try { _f(); } catch (e) { return e; } return null; };
			::stale <- function( _f ) {
				local e = ::err(_f);
				if (typeof e == "string" && e.find("belongs to a map that no longer exists") != null) return true;
				throw "expected the stale-handle error, got: " + e;
			};
			"#,
			"helpers",
		)
		.expect("helpers");
	engine
}

/// Every member of a battle tile kept across `clearScene`, a smaller `resizeScene` and a
/// same-size one, and every native that takes a tile.
#[test]
fn battle_tiles_from_a_map_that_is_gone() {
	let engine = engine();
	engine
		.run_script(
			r##"
			::Tactical.resizeScene(32, 32);
			local t = ::Tactical.getTileSquare(20, 20);
			// `live`: a tile of the map now, if it has any.
			local check = function( t, live ) {
				foreach (f in [
					@() t.IsEmpty, @() t.Level, @() t.Type, @() t.ID, @() t.X, @() t.Coords, @() t.SquareCoords,
					@() t.Pos, @() t.Properties, @() t.Items, @() t.IsVisibleForEntity, @() t.IsVisibleForPlayer,
					@() t.TVTotal, @() t.IsCorpseSpawned,
					function() { t.Level = 1; }, function() { t.IsContainingItems = true; },
					@() t.getNextTile(0), @() t.hasNextTile(0), @() t.getEntity(), @() t.setBrush("x"),
					@() t.setColor("#ffffff"), @() t.setColor(1.0, 1.0, 1.0), @() t.clear(), @() t.clear(1),
					@() t.spawnDetail("x"), @() t.removeObject(),
					@() t.getDistanceTo(live), @() live.getDistanceTo(t), @() t.getDistanceTo(1, 1),
					@() t.isSameTileAs(live), @() live.isSameTileAs(t), @() t.getDirectionTo(live), @() live.getDirectionTo(t),
					@() t.getDirection8To(live), @() live.getDirection8To(t),
					@() t.getPosBetweenThisAnd(live), @() live.getPosBetweenThisAnd(t),
					@() t.hasLineOfSightTo(live, 5), @() live.hasLineOfSightTo(t, 5),
					@() t.addVisibilityForFaction(1), @() t.addVisibilityForCurrentEntity(),
					@() t.addZoneOfControl(1), @() t.removeZoneOfControl(1), @() t.getZoneOfControlCount(1),
					@() t.getZoneOfControlCountOtherThan([1]), @() t.hasZoneOfControlOtherThan([1]),
					@() t.addZoneOfOccupation(1), @() t.getZoneOfOccupationCount(1),
					@() ::Tactical.queryTilesInRange(t, 1, 2, false, [], function( _d, _t ) {}, null),
					@() ::Tactical.fillHeat(t, 3, 1.0),
					@() ::Tactical.getCamera().isCenteredOnTile(t), @() ::Tactical.getCamera().moveToTile(t),
					@() ::Tactical.getCamera().getBestLevelForTile(t),
					@() ::Tactical.getNavigator().findPath(t, live, ::Tactical.getNavigator().createSettings(), 0),
					@() ::Tactical.getNavigator().findPath(live, t, ::Tactical.getNavigator().createSettings(), 0),
					@() ::Tactical.getNavigator().clipPathToDistance(t, 2),
					function() { ::Tactical.getNavigator().createSettings().TileToConsiderEmpty = t; },
				]) {
					assert(::stale(f));
				}
			};
			// Gone: the map is cleared.
			::Tactical.clearScene();
			check(t, t);
			// Smaller: the old index is past the new map's end.
			::Tactical.resizeScene(8, 8);
			check(t, ::Tactical.getTileSquare(1, 1));
			// The same size: the old index names a tile of the new map.
			local u = ::Tactical.getTileSquare(3, 3);
			::Tactical.resizeScene(8, 8);
			check(u, ::Tactical.getTileSquare(1, 1));
			// Tiles of the live map answer.
			local v = ::Tactical.getTileSquare(3, 3), w = v.getNextTile(0);
			v.Level = 2;
			assert(v.Level == 2 && ::Tactical.getTileSquare(3, 3).Level == 2);
			assert(v.getDistanceTo(w) == 1 && w.isSameTileAs(v.getNextTile(0)));
			// Float coordinates truncate, as the original's.
			assert(::Tactical.getTileSquare(3.7, 3.2).isSameTileAs(v));
			assert(::Tactical.getTile(3.7, 4.9).isSameTileAs(::Tactical.getTile(3, 4)));
			"##,
			"battle_tiles",
		)
		.expect("every native refuses a battle tile of a map that is gone");
}

/// A query whose callback clears the battle map stops with the error instead of reading
/// the next tile from the map that is gone.
#[test]
fn a_query_whose_callback_clears_the_battle_map() {
	let engine = engine();
	engine
		.run_script(
			r#"
			::Tactical.resizeScene(16, 16);
			for (local x = 0; x < 16; x++)
				for (local y = 0; y < 16; y++)
					::Tactical.getTileSquare(x, y).Type = 1;
			local centre = ::Tactical.getTileSquare(8, 8), seen = 0;
			assert(::stale(@() ::Tactical.queryTilesInRange(centre, 1, 3, false, [], function( _d, _t ) {
				seen++;
				::Tactical.clearScene();
			}, null)));
			assert(seen == 1);
			"#,
			"battle_query",
		)
		.expect("the query stops at the map that is gone");
}

/// The navigator's path, made on a map that is gone, is no path on the new one.
#[test]
fn the_navigators_path_from_a_map_that_is_gone() {
	let engine = engine();
	engine
		.run_script(
			r#"
			::Tactical.resizeScene(16, 16);
			for (local x = 0; x < 16; x++)
				for (local y = 0; y < 16; y++)
					::Tactical.getTileSquare(x, y).Type = 1;
			local nav = ::Tactical.getNavigator();
			assert(nav.findPath(::Tactical.getTileSquare(2, 2), ::Tactical.getTileSquare(12, 12), nav.createSettings(), 0));
			assert(nav.HasValidPath && nav.NumPathWaypoints > 0);
			::Tactical.clearScene();
			::Tactical.resizeScene(4, 4);
			assert(!nav.HasValidPath && nav.NumPathWaypoints == 0);
			nav.popLastWaypoint();
			assert(nav.NumPathWaypoints == 0);
			"#,
			"battle_path",
		)
		.expect("the old path is dropped");
}

/// Every member of a world tile kept across a smaller `World.resizeScene` and a same-size
/// one, and every native that takes a world tile. `World.clearTiles` keeps the tiles, and
/// their handles.
#[test]
fn world_tiles_from_a_map_that_is_gone() {
	let engine = engine();
	engine
		.run_script(
			r#"
			::World.resizeScene(40, 40);
			local t = ::World.getTileSquare(30, 30);
			::World.clearTiles();
			assert(t.Type == 0 && t.SquareCoords.X == 30);
			local check = function( t ) {
				local live = ::World.getTileSquare(1, 1);
				foreach (f in [
					@() t.Type, @() t.IsFlipped, @() t.HasRoad, @() t.ID, @() t.X, @() t.Coords, @() t.SquareCoords, @() t.Pos,
					function() { t.Type = 1; }, function() { t.IsFlipped = true; }, function() { t.HasRoad = true; },
					@() t.getNextTile(0), @() t.hasNextTile(0), @() t.getDistanceTo(live), @() live.getDistanceTo(t),
					@() t.getDistanceTo(1, 1), @() t.isSameTileAs(live), @() live.isSameTileAs(t),
					@() t.getPosBetweenThisAnd(live), @() t.getTileBetweenThisAnd(live),
					@() t.getSurroundingTilesOfType(1), @() t.getSurroundingTilesNotOfType(1),
					@() t.getDirectionTo(live), @() live.getDirectionTo(t), @() t.getDirection8To(live),
					@() t.spawnDetail("x", 0, 0), @() t.setBrush("x"), @() t.resetBrush(), @() t.getBrush(),
					@() t.clear(), @() t.clearAllBut(1), @() t.hasDetailType(1),
					@() ::World.queryTilesInRange(t, 1, 2, function( _t, _d ) {}, null),
					@() ::World.findNextRegion(t, 3, 0), @() ::World.findNextTileOfType(t, 3, 1, {}),
					@() ::World.getNavigator().findPath(t, live, ::World.getNavigator().createSettings(), 0),
					@() ::World.getNavigator().findPath(live, t, ::World.getNavigator().createSettings(), 0),
					@() ::World.getCamera().moveToTile(t),
				]) {
					assert(::stale(f));
				}
			};
			// Smaller: the old index is past the new map's end.
			::World.resizeScene(10, 10);
			check(t);
			// The same size: the old index names a tile of the new map.
			local u = ::World.getTileSquare(3, 3);
			::World.resizeScene(10, 10);
			check(u);
			local v = ::World.getTileSquare(3, 3);
			v.Type = 2;
			assert(::World.getTileSquare(3, 3).Type == 2 && v.getDistanceTo(v.getNextTile(0)) == 1);
			"#,
			"world_tiles",
		)
		.expect("every native refuses a world tile of a map that is gone");
}

/// A world query whose callback resizes the map stops with the error.
#[test]
fn a_query_whose_callback_resizes_the_world_map() {
	let engine = engine();
	engine
		.run_script(
			r#"
			::World.resizeScene(20, 20);
			local seen = 0;
			assert(::stale(@() ::World.queryTilesInRange(::World.getTileSquare(10, 10), 1, 3, function( _t, _d ) {
				seen++;
				::World.resizeScene(2, 2);
			}, null)));
			assert(seen == 1);
			"#,
			"world_query",
		)
		.expect("the query stops at the map that is gone");
}

/// A navigation path found on a map that is gone: what reads the map raises the error,
/// the bookkeeping of the path itself still answers.
#[test]
fn world_paths_from_a_map_that_is_gone() {
	let engine = engine();
	engine
		.run_script(
			r#"
			::World.resizeScene(20, 20);
			for (local x = 0; x < 20; x++)
				for (local y = 0; y < 20; y++)
					::World.getTileSquare(x, y).Type = 1;
			local nav = ::World.getNavigator();
			local p = nav.findPath(::World.getTileSquare(2, 2), ::World.getTileSquare(15, 15), nav.createSettings(), 0);
			assert(p.getSize() > 3 && p.getCurrent() != null);
			::World.resizeScene(4, 4);
			foreach (f in [@() p.getCurrent(), @() p.getNext(), @() p.getNextNext(), @() p.getLast(),
				@() p.isAtWaypoint(::createVec(0, 0)), @() p.pushBack(::World.getTileSquare(1, 1).Coords),
				@() p.pushFront(::World.getTileSquare(1, 1).Coords)]) {
				assert(::stale(f));
			}
			local n = p.getSize();
			p.pop();
			assert(p.getSize() == n - 1 && !p.isEmpty());
			"#,
			"world_paths",
		)
		.expect("a path of a map that is gone refuses to read it");
}
