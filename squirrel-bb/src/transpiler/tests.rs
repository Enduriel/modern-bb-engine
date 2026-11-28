//! A patched script that doesn't load ([`super::FAIL_LOAD`] makes it so: the encoder and
//! the VM's reader agree on every script tested, so nothing a transpiler can do reaches
//! it today): the script loads as it was, and the failure is blamed on whoever changed
//! it. Mods' and fixes' transpilers otherwise: `tests/transpiler.rs`,
//! `tests/vanilla_fixes.rs`.

use std::collections::HashMap;

use crate::{Engine, FixOutcome, LoadedScript, NativeConfig, ScriptSource, VanillaFixes};

struct Scripts(HashMap<&'static str, &'static str>);

impl ScriptSource for Scripts {
	fn load(&self, path: &str) -> Option<LoadedScript> {
		self.0.get(path).map(|s| LoadedScript::Source(s.as_bytes().to_vec()))
	}
	fn list_prefix(&self, _prefix: &str) -> Option<Vec<String>> {
		None
	}
}

/// Modern Hooks' mod class, as far as the engine uses it (as `tests/transpiler.rs`).
const HOOKS: &str = r#"
	::Hooks <- { SQClass = {} };
	::Hooks.SQClass.Mod <- class {
		ID = null;
		constructor( _id ) { this.ID = _id; }
		function getID() { return this.ID; }
	};
	::Hooks.register <- @( _id, _version, _name ) ::Hooks.SQClass.Mod(_id);
	::Hooks.errors <- [];
	::Hooks.error <- @( _text ) ::Hooks.errors.push(_text);
"#;

/// The relation fix's function, with the bug, and another for a mod.
const FACTION: &str = r#"
	::faction <- { m = { PlayerRelation = 0.0 },
		function addPlayerRelationEx( _r, _reason = "" ) {
			this.m.PlayerRelation = ::Math.minf(100.0, ::Math.max(0.0, this.m.PlayerRelation + _r));
		}
		function getName() { return "Faction"; }
	};
"#;

fn engine() -> Engine<Scripts> {
	let scripts = Scripts(HashMap::from([("scripts/config/modern_hooks", HOOKS), ("scripts/factions/faction", FACTION)]));
	let config = NativeConfig { vanilla_fixes: VanillaFixes::all(), ..NativeConfig::default() };
	let mut engine = Engine::with_config(scripts, &config);
	engine.vm_mut().set_print_handler(|_| {});
	engine.include("scripts/config/modern_hooks").expect("Modern Hooks' config");
	engine
}

/// Load the faction script with its patched code failing to load.
fn load_failing(engine: &Engine<Scripts>) {
	super::FAIL_LOAD.set(true);
	let loaded = engine.include("scripts/factions/faction");
	super::FAIL_LOAD.set(false);
	loaded.expect("the script loads, unpatched");
}

fn relation_outcome(engine: &Engine<Scripts>) -> Option<FixOutcome> {
	engine.modules().vanilla_fixes().into_iter().find(|(id, _)| id == "relation_fraction").map(|(_, o)| o)
}

fn popups(engine: &Engine<Scripts>) -> i64 {
	engine.run_script("::out <- ::Hooks.errors.len();", "read").expect("runs");
	squirrel::SqTable::root(engine.vm()).get::<i64>("out").expect("a count")
}

#[test]
fn only_fixes_changed_it_a_warning_and_the_fix_failed() {
	let engine = engine();
	load_failing(&engine);
	match relation_outcome(&engine) {
		Some(FixOutcome::Failed(why)) => assert!(why.contains("doesn't load"), "{why}"),
		other => panic!("the fix's outcome: {other:?}"),
	}
	assert!(engine.modules().transpiler_errors().is_empty(), "no error, a fix never shows one: {:?}", engine.modules().transpiler_errors());
	assert_eq!(popups(&engine), 0);
	engine.run_script("::faction.m.PlayerRelation = 47.67; ::faction.addPlayerRelationEx(5.0); ::out <- ::faction.m.PlayerRelation;", "run").expect("runs");
	assert_eq!(squirrel::SqTable::root(engine.vm()).get::<i64>("out"), Some(52), "unpatched");
}

#[test]
fn a_mod_changed_it_too_the_error_names_the_mod() {
	let engine = engine();
	engine
		.run_script(
			r#"::Hooks.register("mod_a", "1.0.0", "mod_a").transpile("scripts/factions/faction", "getName", function( _code ) {
				_code.replaceLiteral("Faction", "Guild");
			});"#,
			"mods",
		)
		.expect("registers");
	load_failing(&engine);
	assert!(matches!(relation_outcome(&engine), Some(FixOutcome::Failed(_))), "{:?}", relation_outcome(&engine));
	let errors = engine.modules().transpiler_errors();
	assert_eq!(errors.len(), 1, "{errors:?}");
	assert!(errors[0].starts_with("Mod mod_a"), "{errors:?}");
	assert!(!errors[0].contains("(all)"), "{errors:?}");
	assert!(errors[0].contains("Vanilla fix relation_fraction"), "says what else changed it: {errors:?}");
	assert_eq!(popups(&engine), 1);
}

#[test]
fn when_it_loads_the_fix_applied() {
	let engine = engine();
	engine.include("scripts/factions/faction").expect("loads");
	assert_eq!(relation_outcome(&engine), Some(FixOutcome::Applied));
}
