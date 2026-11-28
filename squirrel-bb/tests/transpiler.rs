//! Transpiler hooks (`mod.transpile`, ROADMAP X17): a mod rewrites a function's code
//! before its script loads. The tests stand in for Modern Hooks with the part of it the
//! engine uses: `::Hooks.SQClass.Mod`, made by a config script as Modern Hooks' is.

use std::collections::HashMap;

use squirrel::SqTable;
use squirrel_bb::{Engine, LoadedScript, ScriptSource};

/// Scripts as source text by path.
struct Scripts(HashMap<&'static str, &'static str>);

impl ScriptSource for Scripts {
	fn load(&self, path: &str) -> Option<LoadedScript> {
		self.0.get(path).map(|s| LoadedScript::Source(s.as_bytes().to_vec()))
	}
	fn list_prefix(&self, _prefix: &str) -> Option<Vec<String>> {
		None
	}
}

/// Modern Hooks' mod class and `register`, as far as the engine uses them.
const HOOKS: &str = r#"
	::Hooks <- { SQClass = {} };
	::Hooks.SQClass.Mod <- class {
		ID = null;
		constructor( _id ) { this.ID = _id; }
		function getID() { return this.ID; }
	};
	::Hooks.register <- @( _id, _version, _name ) ::Hooks.SQClass.Mod(_id);
	// A mod object made before the engine adds `transpile` (Modern Hooks registers
	// vanilla and the DLCs first): it gets the method too.
	::Hooks.early <- ::Hooks.register("vanilla", "1.0.0", "Vanilla");
"#;

/// The engine with `scripts`, after Modern Hooks' config script ran.
fn engine_with(scripts: HashMap<&'static str, &'static str>) -> Engine<Scripts> {
	let mut scripts = scripts;
	scripts.insert("scripts/config/modern_hooks", HOOKS);
	let mut engine = Engine::new(Scripts(scripts));
	engine.vm_mut().set_print_handler(|_| {});
	engine.include("scripts/config/modern_hooks").expect("Modern Hooks' config");
	engine
}

const SKILL: &str = r#"
	::skill <- {
		Chance = 0.25,
		function getChance() { return 0.25; }
		function getName() { return "Slash"; }
		function twice() {
			local f = function () { return 0.25; };
			return f() + 0.5;
		}
	};
"#;

fn engine() -> Engine<Scripts> {
	engine_with(HashMap::from([("scripts/skills/slash", SKILL), ("scripts/consts", "const ANSWER = 42; ::x <- ANSWER;")]))
}

fn float(engine: &Engine<Scripts>, code: &str) -> f64 {
	engine.run_script(&format!("::out <- {code};"), "read").expect("runs");
	SqTable::root(engine.vm()).get::<f64>("out").expect("a float")
}

fn string(engine: &Engine<Scripts>, code: &str) -> String {
	engine.run_script(&format!("::out <- {code};"), "read").expect("runs");
	SqTable::root(engine.vm()).get::<String>("out").expect("a string")
}

#[test]
fn a_literal_change_applies_when_the_script_loads() {
	let engine = engine();
	engine
		.run_script(
			r#"
			::Hooks.register("mod_a", "1.0.0", "mod_a").transpile("scripts/skills/slash", "getChance", function( _code ) {
				_code.setLiteral(_code.findLiteral(0.25), 0.5);
			});
			::Hooks.register("mod_b", "1.0.0", "mod_b").transpile("scripts/skills/slash", "getName", function( _code ) {
				_code.setLiteral(_code.findLiteral("Slash"), "Chop");
			});
			"#,
			"mods",
		)
		.expect("registers");
	engine.include("scripts/skills/slash").expect("loads");
	assert_eq!(float(&engine, "::skill.getChance()"), 0.5);
	assert_eq!(string(&engine, "::skill.getName()"), "Chop");
	assert_eq!(float(&engine, "::skill.Chance"), 0.25, "the body's own 0.25 is another function's literal");
	assert_eq!(float(&engine, "::skill.twice()"), 0.75, "untouched");
	assert!(engine.modules().transpiler_errors().is_empty());
}

#[test]
fn transpilers_chain_in_registration_order() {
	let engine = engine();
	engine
		.run_script(
			r#"
			::Hooks.register("mod_a", "1.0.0", "mod_a").transpile("scripts/skills/slash", "twice.#0", function( _code ) {
				::seenByA <- _code.getLiteral(_code.findLiteral(0.25));
				_code.setLiteral(_code.findLiteral(0.25), 1.0);
			});
			::Hooks.register("mod_b", "1.0.0", "mod_b").transpile("scripts/skills/slash", "twice.#0", function( _code ) {
				_code.setLiteral(_code.findLiteral(1.0), 2.0);
			});
			"#,
			"mods",
		)
		.expect("registers");
	engine.include("scripts/skills/slash").expect("loads");
	assert_eq!(float(&engine, "::skill.twice()"), 2.5);
}

#[test]
fn a_failing_transpiler_is_reported_and_leaves_its_function_alone() {
	let engine = engine();
	engine
		.run_script(
			r#"
			::Hooks.register("mod_bad", "1.0.0", "mod_bad").transpile("scripts/skills/slash", "getChance", function( _code ) {
				_code.setLiteral(_code.findLiteral(0.25), 9.0);
				throw "oops";
			});
			::Hooks.register("mod_missing", "1.0.0", "mod_missing").transpile("scripts/skills/slash", "getName", function( _code ) {
				_code.findLiteral("Bash");
			});
			::Hooks.register("mod_good", "1.0.0", "mod_good").transpile("scripts/skills/slash", "getChance", function( _code ) {
				_code.setLiteral(_code.findLiteral(0.25), 0.75);
			});
			"#,
			"mods",
		)
		.expect("registers");
	engine.include("scripts/skills/slash").expect("loads anyway");
	assert_eq!(float(&engine, "::skill.getChance()"), 0.75, "the throw undid mod_bad's change; mod_good's applies");
	assert_eq!(string(&engine, "::skill.getName()"), "Slash");
	let errors = engine.modules().transpiler_errors();
	assert_eq!(errors.len(), 2, "{errors:#?}");
	assert!(errors[0].contains("mod_bad") && errors[0].contains("\"getChance\"") && errors[0].contains("oops"), "{}", errors[0]);
	assert!(errors[1].contains("mod_missing") && errors[1].contains("no literal \"Bash\""), "{}", errors[1]);
}

#[test]
fn add_throws_for_a_loaded_script_a_missing_script_or_a_bad_path() {
	let engine = engine();
	engine.include("scripts/skills/slash").expect("loads");
	let err = |code: &str| engine.run_script(code, "mod").expect_err(code);
	let loaded = err(r#"::Hooks.register("m", "1.0.0", "m").transpile("scripts/skills/slash", "getChance", @(c) null);"#);
	assert!(loaded.contains("has already loaded"), "{loaded}");
	let missing = err(r#"::Hooks.register("m", "1.0.0", "m").transpile("scripts/nope", "x", @(c) null);"#);
	assert!(missing.contains("no script \"scripts/nope\""), "{missing}");
	let engine2 = self::engine();
	let bad = engine2
		.run_script(r#"::Hooks.register("m", "1.0.0", "m").transpile("scripts/skills/slash", "getChanse", @(c) null);"#, "mod")
		.expect_err("a bad path");
	assert!(bad.contains("no function \"getChanse\"") && bad.contains("getChance (line"), "{bad}");
	let not_fn = engine2
		.run_script(r#"::Hooks.register("m", "1.0.0", "m").transpile("scripts/skills/slash", "getChance", 5);"#, "mod")
		.expect_err("not a function");
	assert!(not_fn.contains("parameter 3 has an invalid type"), "{not_fn}");
	let early = engine2
		.run_script(r#"::Hooks.early.transpile("scripts/skills/slash", "getChance", @(c) null);"#, "mod")
		.map(|_| "registered");
	assert_eq!(early, Ok("registered"), "a mod object made before the method was added has it");
}

#[test]
fn list_functions_reads_the_script_without_running_it() {
	let engine = engine();
	engine
		.run_script(
			r#"
			::list <- ::ModernEngine.Transpiler.listFunctions("scripts/skills/slash");
			::paths <- ::list.map(@(e) e.path);
			::consts <- ::ModernEngine.Transpiler.listFunctions("scripts/consts").len();
			"#,
			"mod",
		)
		.expect("lists");
	assert_eq!(string(&engine, r#"::paths.reduce(@(a, b) a + "," + b)"#), "getChance,getName,twice,twice.#0");
	assert_eq!(string(&engine, "::list[3].name == null ? \"anonymous\" : \"named\""), "anonymous");
	assert_eq!(float(&engine, "::list[2].line.tofloat()"), 6.0);
	assert_eq!(string(&engine, r#"::list[0].params[0]"#), "this");
	engine.run_script("::defined <- (\"skill\" in ::getroottable()) ? \"ran\" : \"not run\";", "check").unwrap();
	assert_eq!(SqTable::root(engine.vm()).get::<String>("defined").as_deref(), Some("not run"));
	engine.run_script("::hasConst <- (\"ANSWER\" in ::getconsttable()) ? \"yes\" : \"no\";", "check").unwrap();
	assert_eq!(SqTable::root(engine.vm()).get::<String>("hasConst").as_deref(), Some("no"), "listing compiled it without keeping its constants");
	// Listing doesn't count as loading: a transpiler can still be added.
	engine
		.run_script(r#"::Hooks.register("m", "1.0.0", "m").transpile("scripts/skills/slash", "getChance", @(c) null);"#, "mod")
		.expect("not loaded yet");
}

#[test]
fn the_code_object_is_spent_once_its_transpiler_returns() {
	let engine = engine();
	engine
		.run_script(
			r#"
			::Hooks.register("m", "1.0.0", "m").transpile("scripts/skills/slash", "getChance", function( _code ) { ::kept <- _code; });
			"#,
			"mod",
		)
		.unwrap();
	engine.include("scripts/skills/slash").unwrap();
	let err = engine.run_script("::kept.setLiteral(0, 1.0);", "late").expect_err("spent");
	assert!(err.contains("already loaded"), "{err}");
}

const COMBAT: &str = r#"
	::combat <- {
		Log = [],
		function getHitchance( _target ) { return 50; }
		function onUse( _user, _targetTile ) {
			local chance = this.getHitchance(_targetTile) * 0.25;
			local bonus = 0.25;
			return chance + bonus;
		}
		function count( _n ) {
			local total = 0;
			for (local i = 0; i < _n; i++) { total += i; }
			return total;
		}
	};
"#;

fn combat() -> Engine<Scripts> {
	engine_with(HashMap::from([("scripts/combat", COMBAT)]))
}

fn run(engine: &Engine<Scripts>, mods: &str) {
	engine.run_script(mods, "mods").expect("registers");
	engine.include("scripts/combat").expect("loads");
}

#[test]
fn a_matcher_changes_one_use_of_a_literal() {
	let engine = combat();
	run(&engine, r#"
		::Hooks.register("m", "1.0.0", "m").transpile("scripts/combat", "onUse", function( _code ) {
			_code.matcher().find(::ModernEngine.Transpiler.Op.Load, { literal = 0.25 }).setLiteral(0.5);
		});
	"#);
	// 50 * 0.5 + 0.25: the bonus's 0.25 is the same literal, and stays.
	assert_eq!(float(&engine, "::combat.onUse(null, null)"), 25.25);
}

/// A matcher stays on the instruction it found while `_code` inserts code before it,
/// and its next find starts after that instruction still.
#[test]
fn a_matcher_follows_its_instruction_when_code_is_inserted_before_it() {
	let engine = combat();
	run(&engine, r#"
		::Hooks.register("m", "1.0.0", "m").transpile("scripts/combat", "onUse", function( _code ) {
			local m = _code.matcher().find(::ModernEngine.Transpiler.Op.Load, { literal = 0.25 });
			::before <- m.pos();
			_code.insertBefore(0, [{ op = "LoadInt", a = "_targetTile", b = 7 }]);
			::after <- m.pos();
			m.setLiteral(0.5);
			// The bonus's 0.25, not the first one again.
			m.find(::ModernEngine.Transpiler.Op.Load, { literal = 0.25 }).setLiteral(1.0);
		});
	"#);
	assert!(engine.modules().transpiler_errors().is_empty(), "{:#?}", engine.modules().transpiler_errors());
	assert_eq!(float(&engine, "::after.tofloat()"), float(&engine, "::before.tofloat()") + 1.0);
	assert_eq!(float(&engine, "::combat.onUse(null, null)"), 26.0, "50 * 0.5 + 1.0");
}

/// Once `_code` removes the instruction a matcher found, the matcher says so rather
/// than change another one.
#[test]
fn a_matcher_whose_instruction_was_removed_throws() {
	let engine = combat();
	run(&engine, r#"
		::Hooks.register("m", "1.0.0", "m").transpile("scripts/combat", "onUse", function( _code ) {
			local m = _code.matcher().find(::ModernEngine.Transpiler.Op.Load, { literal = 0.25 });
			_code.remove(m.pos());
			m.set({ op = "LoadInt", b = 1 });
		});
		::Hooks.register("n", "1.0.0", "n").transpile("scripts/combat", "count", function( _code ) {
			local m = _code.matcher().find(::ModernEngine.Transpiler.Op.Return, { a = 1 });
			_code.remove(m.pos());
			m.get();
		});
	"#);
	let errors = engine.modules().transpiler_errors();
	assert_eq!(errors.len(), 2, "{errors:#?}");
	for e in &errors {
		assert!(e.contains("the instruction the matcher on") && e.contains("has been removed from the code"), "{e}");
	}
	assert_eq!(float(&engine, "::combat.onUse(null, null)"), 12.75, "left as it was");
	assert_eq!(float(&engine, "::combat.count(4).tofloat()"), 6.0, "left as it was");
}

#[test]
fn call_hook_calls_a_mods_function_with_locals_and_can_replace_a_value() {
	let engine = combat();
	run(&engine, r#"
		::seen <- [];
		::Hooks.register("m", "1.0.0", "m").transpile("scripts/combat", "onUse", function( _code ) {
			local m = _code.matcher().find(::ModernEngine.Transpiler.Op.Call, { callee = "getHitchance" });
			m.insertBefore(_code.callHook(function( _self, _tile ) { ::seen.push(_tile); }, ["this", "_targetTile"]));
			// Right after `chance` is worked out: chance = hook(chance), doubling it.
			local mul = _code.find(::ModernEngine.Transpiler.Op.Mul);
			_code.insertAfter(mul, _code.callHook(@(_c) _c * 2, ["chance"], "chance"));
		});
	"#);
	assert!(engine.modules().transpiler_errors().is_empty(), "{:#?}", engine.modules().transpiler_errors());
	assert_eq!(float(&engine, "::combat.onUse(null, \"tile\")"), 25.25, "(50 * 0.25) * 2 + 0.25");
	assert_eq!(string(&engine, "::seen[0]"), "tile");
	// A closure made from the function later (a hook framework's wrapper) runs it too.
	engine.run_script("local old = ::combat.onUse; ::combat.onUse <- function( _u, _t ) { return old(_u, _t) + 1; };", "wrap").unwrap();
	assert_eq!(float(&engine, "::combat.onUse(null, \"again\")"), 26.25);
	assert_eq!(string(&engine, "::seen[1]"), "again");
}

#[test]
fn code_the_verifier_rejects_is_reported_and_not_loaded() {
	let engine = combat();
	run(&engine, r#"
		::Hooks.register("mod_bad", "1.0.0", "mod_bad").transpile("scripts/combat", "onUse", function( _code ) {
			_code.insertBefore(0, [{ op = ::ModernEngine.Transpiler.Op.Load, a = 2, b = 999 }]);
		});
		::Hooks.register("mod_jump", "1.0.0", "mod_jump").transpile("scripts/combat", "count", function( _code ) {
			// Inserted before the loop's exit, skipped by its jump: valid, unchanged result.
			local ret = _code.find(::ModernEngine.Transpiler.Op.Return, { a = 1 });
			_code.insertBefore(ret, [{ op = "LoadInt", a = "total", b = 100 }]);
		});
	"#);
	assert_eq!(float(&engine, "::combat.onUse(null, null)"), 12.75, "left as it was");
	assert_eq!(float(&engine, "::combat.count(4).tofloat()"), 6.0, "the loop's exit jumps past the new code");
	let errors = engine.modules().transpiler_errors();
	assert_eq!(errors.len(), 1, "{errors:#?}");
	assert!(errors[0].contains("mod_bad") && errors[0].contains("unsafe to run") && errors[0].contains("a literal outside"), "{}", errors[0]);
	assert!(errors[0].contains("(`Load"), "names the instruction: {}", errors[0]);
}

#[test]
fn take_jumps_moves_the_jumps_onto_the_inserted_code() {
	let engine = combat();
	run(&engine, r#"
		::Hooks.register("m", "1.0.0", "m").transpile("scripts/combat", "count", function( _code ) {
			_code.matcher().find(::ModernEngine.Transpiler.Op.Return, { a = 1 }).insertBefore([{ op = "LoadInt", a = "total", b = 100 }], true);
		});
	"#);
	assert_eq!(float(&engine, "::combat.count(4).tofloat()"), 100.0);
}

#[test]
fn lookups_that_find_nothing_throw_naming_what_they_looked_for() {
	let engine = combat();
	run(&engine, r#"
		::Hooks.register("m", "1.0.0", "m").transpile("scripts/combat", "onUse", function( _code ) {
			_code.matcher().find(::ModernEngine.Transpiler.Op.Call, { callee = "getHitChance" });
		});
	"#);
	let errors = engine.modules().transpiler_errors();
	assert!(errors[0].contains("no Call with { callee = \"getHitChance\" } in \"onUse\" in \"scripts/combat\""), "{}", errors[0]);
}

#[test]
fn disassembly_and_opcodes_for_mod_authors() {
	let engine = combat();
	engine
		.run_script(
			r#"
			::text <- ::ModernEngine.Transpiler.disassemble("scripts/combat", "onUse");
			::load <- ::ModernEngine.Transpiler.Op.Load;
			::Hooks.register("m", "1.0.0", "m").transpile("scripts/combat", "count", function( _code ) {
				::fromCode <- _code.disassemble();
				::first <- _code.get(0);
				::params <- _code.getParams();
			});
			"#,
			"mods",
		)
		.unwrap();
	engine.include("scripts/combat").unwrap();
	let text = string(&engine, "::text");
	assert!(text.starts_with("function onUse(this, _user, _targetTile)"), "{text}");
	assert!(text.contains("PrepCallK") && text.contains("(\"getHitchance\")"), "{text}");
	assert_eq!(float(&engine, "::load.tofloat()"), 1.0);
	assert!(string(&engine, "::fromCode").contains("Return"));
	assert_eq!(string(&engine, "::params.reduce(@(a, b) a + \",\" + b)"), "this,_n");
	assert_eq!(float(&engine, "::first.line.tofloat()"), 11.0);
}

#[test]
fn too_late_says_what_loaded_the_script_and_what_to_do() {
	let engine = engine_with(HashMap::from([
		("scripts/early", "::early <- 1;"),
		("scripts/skills/slash", SKILL),
		("scripts/!mods_preload/mod_a", "::include(\"scripts/skills/slash\");"),
		("scripts/!mods_preload/~~modern_hooks", "::queued <- function() { ::include(\"scripts/late\"); };\n::queued();"),
		("scripts/late", "::late <- 1;"),
	]));
	let err = |engine: &Engine<Scripts>, script: &str| {
		engine
			.run_script(&format!(r#"::Hooks.register("mod_b", "1.0.0", "B").transpile("{script}", "", @(c) null);"#), "mod")
			.expect_err(script)
	};
	engine.include("scripts/early").unwrap();
	let before = err(&engine, "scripts/early");
	assert!(before.contains("mod_b: transpile(\"scripts/early\", \"\")") && before.contains("before any mod's code runs"), "{before}");
	engine.include("scripts/!mods_preload/mod_a").unwrap();
	let by_mod = err(&engine, "scripts/skills/slash");
	assert!(by_mod.contains("(by scripts/!mods_preload/mod_a.nut:1)") && by_mod.contains("QueueBucket.First"), "{by_mod}");
	engine.include("scripts/!mods_preload/~~modern_hooks").unwrap();
	let queue = err(&engine, "scripts/late");
	assert!(queue.contains("(by scripts/!mods_preload/~~modern_hooks.nut:1) during Modern Hooks' queue"), "{queue}");
}

#[test]
fn without_modern_hooks_there_is_no_transpile() {
	let mut engine = Engine::new(Scripts(HashMap::from([("scripts/skills/slash", SKILL)])));
	engine.vm_mut().set_print_handler(|_| {});
	engine.include("scripts/skills/slash").unwrap();
	engine.run_script("::has <- (\"add\" in ::ModernEngine.Transpiler) ? \"yes\" : \"no\";", "check").unwrap();
	assert_eq!(string(&engine, "::has"), "no", "registering is mod.transpile only");
	assert_eq!(float(&engine, "::ModernEngine.Transpiler.Op.Load.tofloat()"), 1.0, "the utilities don't need Modern Hooks");
}
