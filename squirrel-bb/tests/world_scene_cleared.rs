//! A script that empties the world (`World.clearScene()`, which a load also does) from
//! inside an entity callback: the think pass's `onUpdate`, the render pass's
//! `onDiscovered`/`onVisibleToPlayer`, or an `onFinish`. The pass that was running ends
//! there, on the cleared scene: no entity of the old scene is visited again, and one
//! spawned after the clear is not mistaken for the entity whose slot it took.
//! Self-contained in-memory source (no game data).

use std::collections::HashMap;

use squirrel::{SqArray, SqTable};
use squirrel_bb::{Engine, LoadedScript, SaveFormat, ScriptSource};

struct MemSource(HashMap<String, String>);

impl ScriptSource for MemSource {
	fn load(&self, path: &str) -> Option<LoadedScript> {
		self.0.get(path).map(|s| LoadedScript::Source(s.clone().into_bytes()))
	}
	fn list_prefix(&self, _prefix: &str) -> Option<Vec<String>> {
		None
	}
}

/// A party whose callbacks log `<name>:<callback>` and then run what `::Act` holds for
/// that line, if anything. Its `onInit` runs `::OnInit`, if set.
fn sources() -> MemSource {
	let mut m = HashMap::new();
	m.insert(
		"scripts/entity/world/party".into(),
		r#"
		this.party <- {
			m = { Name = "" },
			function note( _what ) {
				local line = this.m.Name + ":" + _what;
				::Log.push(line);
				if (line in ::Act) ::Act[line]();
			}
			function onInit() {
				this.addSprite("body");
				this.registerThinker();
				if (::OnInit != null) ::OnInit();
			}
			function onSerialize( _out ) { _out.writeString(this.m.Name); }
			function onDeserialize( _in ) { this.m.Name = _in.readString(); }
			function onUpdate() { this.note("onUpdate"); }
			function onFinish() { this.note("onFinish"); }
			function onDiscovered() { this.note("onDiscovered"); }
			function onVisibleToPlayer() { this.note("onVisibleToPlayer"); }
		};
		"#
		.into(),
	);
	MemSource(m)
}

/// An engine with a map, fog off (every entity is in sight), some real time on the
/// clock (the sight pass waits for it), and `::spawn(name)`: a registered thinker.
fn engine() -> Engine<MemSource> {
	let engine = Engine::new(sources());
	engine
		.run_script(
			r#"
			::Log <- [];
			::Act <- {};
			::OnInit <- null;
			this.World.resizeScene(8, 8);
			this.World.setFogOfWar(false);
			// As the world state's: the save's version decides how the original's layout reads.
			this.World.setOnBeforeSaveCallback(function( _out ) { _out.getMetaData().setVersion(65); });
			::spawn <- function( _name ) {
				local e = ::World.spawnEntity("scripts/entity/world/party", ::World.getTileSquare(3, 3).Coords);
				e.m.Name = _name;
				return e;
			};
			"#,
			"setup",
		)
		.expect("set up");
	engine.tick(1000.0);
	engine
}

fn run(engine: &Engine<MemSource>, code: &str) {
	engine.run_script(code, "test").expect("script runs");
}

/// `::Log`, emptied.
fn take_log(engine: &Engine<MemSource>) -> Vec<String> {
	let log = SqTable::root(engine.vm()).get::<SqArray>("Log").expect("::Log").to_vec::<String>();
	run(engine, "::Log.clear();");
	log
}

fn think(engine: &Engine<MemSource>) {
	engine.world_entities().scene_update_hook()(engine.vm()).expect("the think pass ends cleanly");
}

fn render(engine: &Engine<MemSource>) {
	engine.world_entities().scene_render_hook()(engine.vm()).expect("the render pass ends cleanly");
}

#[test]
fn clearing_the_scene_in_on_update_ends_the_think_pass() {
	let engine = engine();
	run(
		&engine,
		r#"
		::spawn("a"); ::spawn("b"); ::spawn("c");
		::Act["b:onUpdate"] <- @() ::World.clearScene();
		"#,
	);
	think(&engine);
	assert_eq!(take_log(&engine), ["a:onUpdate", "b:onUpdate"], "c went with the scene");
	assert_eq!(engine.world_entities().count(), 0);
	assert_eq!(engine.world_entities().thinker_count(), 0);
	// The next pass runs on the empty scene, and the one after on a new one.
	think(&engine);
	run(&engine, r#"::spawn("d");"#);
	think(&engine);
	assert_eq!(take_log(&engine), ["d:onUpdate"]);
}

/// The entities a callback makes after clearing take the first slots again: the pass
/// that was running must not take them for the ones it was visiting.
#[test]
fn entities_spawned_after_the_clear_are_not_the_pass_s() {
	let engine = engine();
	run(
		&engine,
		r#"
		::spawn("a"); ::spawn("b"); ::spawn("c");
		::Act["a:onUpdate"] <- function() {
			::World.clearScene();
			::spawn("x"); ::spawn("y"); ::spawn("z");
		};
		"#,
	);
	think(&engine);
	assert_eq!(take_log(&engine), ["a:onUpdate"], "the pass ended with the old scene");
	assert_eq!(engine.world_entities().count(), 3);
	assert_eq!(engine.world_entities().thinker_count(), 3, "the new ones stay registered");
	think(&engine);
	assert_eq!(take_log(&engine), ["x:onUpdate", "y:onUpdate", "z:onUpdate"]);
}

#[test]
fn clearing_the_scene_when_first_seen_ends_the_render_pass() {
	for callback in ["onDiscovered", "onVisibleToPlayer"] {
		let engine = engine();
		run(
			&engine,
			&format!(
				r#"
				::spawn("a"); ::spawn("b"); ::spawn("c");
				::Act["b:{callback}"] <- function() {{
					::World.clearScene();
					::spawn("x");
				}};
				"#
			),
		);
		render(&engine);
		let log = take_log(&engine);
		assert_eq!(log.last().map(String::as_str), Some(format!("b:{callback}").as_str()), "{log:?}");
		assert!(!log.iter().any(|l| l.starts_with("c:") || l.starts_with("x:")), "{log:?}");
		assert_eq!(engine.world_entities().count(), 1);
		// The new scene's entity is seen by the next pass (a cleared scene has its fog
		// back).
		run(&engine, "::World.setFogOfWar(false);");
		render(&engine);
		assert_eq!(take_log(&engine), ["x:onDiscovered", "x:onVisibleToPlayer"]);
	}
}

/// `die()` runs `onFinish` and then lets go of the entity's record, which a clear in
/// that `onFinish` has already dropped (and whose slot a new entity may have).
#[test]
fn clearing_the_scene_in_on_finish_leaves_the_new_scene_alone() {
	let engine = engine();
	run(
		&engine,
		r#"
		local a = ::spawn("a");
		::spawn("b");
		::Act["a:onFinish"] <- function() {
			::World.clearScene();
			::Kept <- ::spawn("x");
		};
		local id = a.getID();
		a.die();
		assert(::World.getEntityByID(id) == null);
		assert(::World.getEntityByID(::Kept.getID()) == ::Kept);
		"#,
	);
	assert_eq!(take_log(&engine), ["a:onFinish"]);
	assert_eq!(engine.world_entities().count(), 1);
	think(&engine);
	assert_eq!(take_log(&engine), ["x:onUpdate"]);
}

/// An entity whose `fadeAndDie` delay is over dies in whichever pass visits it next.
#[test]
fn clearing_the_scene_as_a_faded_entity_dies_ends_either_pass() {
	for pass in [think as fn(&Engine<MemSource>), render] {
		let engine = engine();
		run(
			&engine,
			r#"
			::spawn("a").fadeAndDie();
			::spawn("b");
			::Act["a:onFinish"] <- function() {
				::World.clearScene();
				::spawn("x");
			};
			"#,
		);
		engine.tick(1000.0);
		pass(&engine);
		assert_eq!(take_log(&engine), ["a:onFinish"]);
		assert_eq!(engine.world_entities().count(), 1);
		assert_eq!(engine.world_entities().thinker_count(), 1);
	}
}

/// A load drops the scene as `clearScene` does, and makes the saved one in its place.
#[test]
fn loading_a_save_in_on_update_ends_the_think_pass() {
	for format in [SaveFormat::Own, SaveFormat::Original] {
		let engine = engine();
		engine.saves().set_format(format);
		run(
			&engine,
			r#"
			::spawn("x"); ::spawn("y"); ::spawn("z");
			::World.save("bb_probe_cleared", null);
			::World.clearScene();
			::spawn("a"); ::spawn("b"); ::spawn("c");
			::Act["a:onUpdate"] <- @() ::World.load("bb_probe_cleared");
			"#,
		);
		think(&engine);
		assert_eq!(take_log(&engine), ["a:onUpdate"], "{format:?}: the loaded scene waits for the next pass");
		assert_eq!(engine.world_entities().count(), 3, "{format:?}");
		think(&engine);
		assert_eq!(take_log(&engine), ["x:onUpdate", "y:onUpdate", "z:onUpdate"], "{format:?}");
	}
}

/// An entity's `onInit` that empties the world while a load is creating it: the load
/// fails with an error the scripts get, and the entities made so far are gone.
#[test]
fn clearing_the_scene_in_on_init_fails_the_load() {
	for format in [SaveFormat::Own, SaveFormat::Original] {
		let engine = engine();
		engine.saves().set_format(format);
		run(
			&engine,
			r#"
			::spawn("x"); ::spawn("y");
			::World.save("bb_probe_cleared", null);
			::OnInit = @() ::World.clearScene();
			local error = null;
			try { ::World.load("bb_probe_cleared"); } catch (e) { error = e; }
			::OnInit = null;
			assert(error != null);
			assert(error.find("emptied the world") != null);
			"#,
		);
		assert_eq!(engine.world_entities().count(), 0, "{format:?}");
		run(&engine, r#"::spawn("d");"#);
		think(&engine);
		assert_eq!(take_log(&engine), ["d:onUpdate"], "{format:?}");
	}
}
