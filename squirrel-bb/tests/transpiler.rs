//! Transpiler hooks (`ModernEngine.Transpiler`, ROADMAP X17): a mod rewrites a
//! function's code before its script loads.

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
	let mut engine = Engine::new(Scripts(HashMap::from([
		("scripts/skills/slash", SKILL),
		("scripts/consts", "const ANSWER = 42; ::x <- ANSWER;"),
	])));
	engine.vm_mut().set_print_handler(|_| {});
	engine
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
			::ModernEngine.Transpiler.add("mod_a", "scripts/skills/slash", "getChance", function( _code ) {
				_code.setLiteral(_code.findLiteral(0.25), 0.5);
			});
			::ModernEngine.Transpiler.add("mod_b", "scripts/skills/slash", "getName", function( _code ) {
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
			::ModernEngine.Transpiler.add("mod_a", "scripts/skills/slash", "twice.#0", function( _code ) {
				::seenByA <- _code.getLiteral(_code.findLiteral(0.25));
				_code.setLiteral(_code.findLiteral(0.25), 1.0);
			});
			::ModernEngine.Transpiler.add("mod_b", "scripts/skills/slash", "twice.#0", function( _code ) {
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
			::ModernEngine.Transpiler.add("mod_bad", "scripts/skills/slash", "getChance", function( _code ) {
				_code.setLiteral(_code.findLiteral(0.25), 9.0);
				throw "oops";
			});
			::ModernEngine.Transpiler.add("mod_missing", "scripts/skills/slash", "getName", function( _code ) {
				_code.findLiteral("Bash");
			});
			::ModernEngine.Transpiler.add("mod_good", "scripts/skills/slash", "getChance", function( _code ) {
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
	let loaded = err(r#"::ModernEngine.Transpiler.add("m", "scripts/skills/slash", "getChance", @(c) null);"#);
	assert!(loaded.contains("has already loaded"), "{loaded}");
	let missing = err(r#"::ModernEngine.Transpiler.add("m", "scripts/nope", "x", @(c) null);"#);
	assert!(missing.contains("no script \"scripts/nope\""), "{missing}");
	let engine2 = self::engine();
	let bad = engine2
		.run_script(r#"::ModernEngine.Transpiler.add("m", "scripts/skills/slash", "getChanse", @(c) null);"#, "mod")
		.expect_err("a bad path");
	assert!(bad.contains("no function \"getChanse\"") && bad.contains("getChance (line"), "{bad}");
	let not_fn = engine2
		.run_script(r#"::ModernEngine.Transpiler.add("m", "scripts/skills/slash", "getChance", 5);"#, "mod")
		.expect_err("not a function");
	assert!(not_fn.contains("parameter 4 has an invalid type"), "{not_fn}");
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
		.run_script(r#"::ModernEngine.Transpiler.add("m", "scripts/skills/slash", "getChance", @(c) null);"#, "mod")
		.expect("not loaded yet");
}

#[test]
fn the_code_object_is_spent_once_its_transpiler_returns() {
	let engine = engine();
	engine
		.run_script(
			r#"
			::ModernEngine.Transpiler.add("m", "scripts/skills/slash", "getChance", function( _code ) { ::kept <- _code; });
			"#,
			"mod",
		)
		.unwrap();
	engine.include("scripts/skills/slash").unwrap();
	let err = engine.run_script("::kept.setLiteral(0, 1.0);", "late").expect_err("spent");
	assert!(err.contains("already loaded"), "{err}");
}
