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
