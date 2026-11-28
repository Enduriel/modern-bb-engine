//! Transpiler hooks (ROADMAP X17) in the game's real preload, with Modern Hooks from the
//! reference mod corpus (`bb_engine::mod_corpus`): a mod's `mod.transpile` changes a
//! vanilla function as its script loads. Skips without the Steam install or the corpus.

use std::io::Write;
use std::path::{Path, PathBuf};

use bb_engine::{harness, tactical_player as player};

/// A Modern Hooks mod whose preload file sorts before the engine's own
/// (`mod_modern_engine`), so it sees whether `transpile` is there that early.
fn transpiling_mod(dir: &Path) -> PathBuf {
	let path = dir.join("mod_aa_transpiles.zip");
	let mut zip = zip::ZipWriter::new(std::fs::File::create(&path).unwrap());
	zip.start_file("scripts/!mods_preload/mod_aa_transpiles.nut", zip::write::SimpleFileOptions::default()).unwrap();
	write!(
		zip,
		r#"local mod = ::Hooks.register("mod_aa_transpiles", "1.0.0", "Transpiles");
mod.require("mod_modern_engine");
::bb_test_early <- ("transpile" in mod);
::bb_test_listed <- ::ModernEngine.Transpiler.listFunctions("scripts/skills/actives/slash").map(@(e) e.path).find("create") != null;
mod.queue(function() {{
	mod.transpile("scripts/skills/actives/slash", "create", function( _code ) {{
		// `this.m.Name = "Slash"` loads both literals with one DLoad: any instruction
		// reading "Slash", and the literal the filter matched is the one replaced.
		_code.matcher().find(null, {{ literal = "Slash" }}).setLiteral("Chop");
		_code.insertBefore(0, _code.callHook(function( _skill ) {{ ::bb_test_created <- true; }}, ["this"]));
	}});
	try
	{{
		mod.transpile("scripts/config/global", "", @(_code) null);
	}}
	catch (error)
	{{
		::bb_test_too_early <- error;
	}}
}}, ::Hooks.QueueBucket.First);
"#
	)
	.unwrap();
	zip.finish().unwrap();
	path
}

fn eval(engine: &harness::GameEngine, expr: &str) -> String {
	player::eval_string(engine, expr).unwrap().unwrap_or_default()
}

#[test]
fn a_mod_transpiles_a_vanilla_function_through_modern_hooks() {
	let data = Path::new(harness::STEAM_DATA_DIR);
	if !data.exists() {
		return harness::skip(format!("{} not present", harness::STEAM_DATA_DIR));
	}
	let hooks = match bb_engine::mod_corpus::reference() {
		Ok(corpus) => corpus.find("mod_modern_hooks").expect("Modern Hooks in the reference mod corpus").clone(),
		Err(bb_engine::mod_corpus::CorpusError::Absent(why)) => return harness::skip(why),
		Err(e) => panic!("{e}"),
	};
	let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("transpiler_vanilla");
	let _ = std::fs::remove_dir_all(&dir);
	std::fs::create_dir_all(&dir).unwrap();
	let mut archives = harness::data_archives(data).unwrap();
	archives.push(hooks);
	archives.push(transpiling_mod(&dir));
	let engine = harness::open_mounted(data, archives, |_| {}).expect("open with the mods");
	harness::load_config(&engine).expect("the game's preload");

	assert_eq!(eval(&engine, "::Hooks.Popup.m.TextCache"), "", "no errors");
	assert!(engine.modules().transpiler_errors().is_empty(), "{:#?}", engine.modules().transpiler_errors());
	assert_eq!(eval(&engine, "::bb_test_early.tostring()"), "true", "on mod objects before any mod's preload file runs");
	assert_eq!(eval(&engine, "::bb_test_listed.tostring()"), "true");
	assert_eq!(eval(&engine, r#"::new("scripts/skills/actives/slash").getName()"#), "Chop");
	assert_eq!(eval(&engine, "(\"bb_test_created\" in ::getroottable()).tostring()"), "true", "the hook ran in create");
	let too_early = eval(&engine, "::bb_test_too_early");
	assert!(too_early.contains("\"scripts/config/global\" has already loaded") && too_early.contains("before any mod's code runs"), "{too_early}");
}
