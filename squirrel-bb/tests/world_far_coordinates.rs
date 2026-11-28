//! Positions, tile coordinates and counts far beyond any map, as a script's slip can
//! make them (a division by zero, an uninitialised value): the world's natives answer
//! with a tile on the map or a script error, never an overflow or an allocation the
//! size of the number. Self-contained in-memory source (no game data).

use std::collections::HashMap;

use squirrel_bb::{Engine, LoadedScript, ScriptSource};

struct MemSource(HashMap<String, String>);

impl ScriptSource for MemSource {
	fn load(&self, path: &str) -> Option<LoadedScript> {
		self.0.get(path).map(|s| LoadedScript::Source(s.clone().into_bytes()))
	}
	fn list_prefix(&self, _prefix: &str) -> Option<Vec<String>> {
		None
	}
}

/// An engine with an 8 x 8 map, a bare party class, `::Inf`, and `::raises(f)`: the
/// error `f` throws, or null.
fn engine() -> Engine<MemSource> {
	let mut m = HashMap::new();
	m.insert(
		"scripts/entity/world/party".to_string(),
		r#"this.party <- { m = {}, function onInit() {} };"#.to_string(),
	);
	let engine = Engine::new(MemSource(m));
	engine
		.run_script(
			r#"
			this.World.resizeScene(8, 8);
			::Inf <- 1e308 * 10.0;
			::Party <- "scripts/entity/world/party";
			::raises <- function( _f ) {
				try { _f(); } catch (e) { return e; }
				return null;
			};
			::onMap <- function( _c ) {
				local size = ::World.getMapSize();
				local row = _c.Y + _c.X / 2;
				return _c.X >= 0 && _c.X < size.X && row >= 0 && row < size.Y;
			};
			"#,
			"setup",
		)
		.expect("set up");
	engine
}

fn run(engine: &Engine<MemSource>, code: &str) {
	engine.run_script(code, "test").expect("script runs");
}

#[test]
fn a_position_at_infinity_is_over_a_tile_at_the_map_s_edge() {
	let engine = engine();
	run(
		&engine,
		r#"
		foreach (x in [::Inf, -::Inf, 1e30, -1e30, 0.0])
			foreach (y in [::Inf, -::Inf, 1e30, -1e30, 0.0])
				assert(::onMap(::World.worldToTile(createVec(x, y))));

		local e = ::World.spawnEntity(::Party, ::World.getTileSquare(3, 3).Coords);
		e.setPos(createVec(1.0 / 0.0, 0));
		assert(e.getPos().X == ::Inf);
		assert(::onMap(e.getTile().Coords));
		e.setPos(createVec(-::Inf, -::Inf));
		assert(::onMap(e.getTile().Coords));
		::World.getAllEntitiesAndOneLocationAtPos(createVec(::Inf, ::Inf), 100.0);
		"#,
	);
}

/// The original's integers are 32 bits wide, so its tile coordinates are; ours are 64.
#[test]
fn a_spawn_at_coordinates_past_32_bits_is_a_script_error() {
	let engine = engine();
	run(
		&engine,
		r#"
		local huge = 0x7FFFFFFFFFFFFFFF;
		foreach (name in ["spawnEntity", "spawnLocation"])
			foreach (at in [[huge, huge], [2, huge], [-huge - 1, 0], [0, -huge - 1], [0x80000000, 0]])
			{
				local error = ::raises(@() ::World[name](::Party, at[0], at[1]));
				assert(error != null && error.find("32-bit") != null);
			}
		"#,
	);
	assert_eq!(engine.world_entities().count(), 0, "nothing was made");
}

/// One flag per footprint type is asked for; a footprint's type is 16 bits wide, so a
/// count past 65536 is a script error.
#[test]
fn footprint_flags_are_counted_in_footprint_types() {
	let engine = engine();
	run(
		&engine,
		r#"
		local at = createVec(0, 0);
		assert(::World.getAllFootprintsAtPos(at, 26).len() == 26);
		assert(::World.getAllFootprintsAtPos(at, -1).len() == 0);
		assert(::World.getAllFootprintsAtPos(at, 65536).len() == 65536);
		foreach (count in [65537, 1e18, ::Inf])
		{
			local error = ::raises(@() ::World.getAllFootprintsAtPos(at, count));
			assert(error != null && error.find("flags asked for") != null);
		}
		"#,
	);
}

/// A label's draw key is its entity's Z offset less a constant, and an entity's its
/// position's plus the offset.
#[test]
fn a_z_offset_past_32_bits_is_a_script_error() {
	let engine = engine();
	run(
		&engine,
		r#"
		local e = ::World.spawnEntity(::Party, ::World.getTileSquare(3, 3).Coords);
		local huge = 0x7FFFFFFFFFFFFFFF;
		foreach (z in [huge, -huge - 1, 0x80000000])
		{
			local error = ::raises(@() e.setZOffset(z));
			assert(error != null && error.find("32-bit") != null);
		}
		assert(e.getZOffset() == 0);
		e.setZOffset(-0x80000000);
		e.addLabel("name");
		e.setZOffset(0x7FFFFFFF);
		e.addLabel("other");
		"#,
	);
	// The scene a renderer reads adds the offset to the entity's key.
	let _ = engine.world_scene();
}

/// Tile coordinates up to the integer limits are on no map: the lookups say so.
#[test]
fn tile_lookups_far_off_the_map_find_no_tile() {
	let engine = engine();
	run(
		&engine,
		r#"
		local huge = 0x7FFFFFFFFFFFFFFF;
		foreach (c in [[huge, huge], [2, huge], [-huge - 1, -huge - 1], [-3, -huge - 1], [huge, -huge - 1]])
		{
			assert(::World.getTile(c[0], c[1]) == null);
			assert(!::World.isValidTile(c[0], c[1]));
			assert(!::World.isValidTileSquare(c[0], c[1]));
			::raises(@() ::World.getTileSquare(c[0], c[1]));
			::World.tileToWorld(c[0], c[1]);
			// A `vec2i` a script wrote such numbers into.
			local coords = ::World.getTileSquare(3, 3).Coords;
			coords.X = c[0];
			coords.Y = c[1];
			assert(::World.getTile(coords) == null);
			::World.tileToWorld(coords);
			assert(::raises(@() ::World.spawnEntity(::Party, coords)) != null);
		}
		"#,
	);
}

/// The tiles within a radius are those of the map within it, however large it is.
#[test]
fn uncovering_the_fog_within_any_radius_stays_on_the_map() {
	let engine = engine();
	run(
		&engine,
		r#"
		foreach (radius in [::Inf, 1e30, -::Inf, -1e30])
			::World.uncoverFogOfWar(createVec(700.0, 500.0), radius);
		assert(::World.getTileSquare(7, 7).IsDiscovered);
		"#,
	);
}
