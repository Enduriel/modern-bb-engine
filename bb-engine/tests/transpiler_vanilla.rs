//! Transpiler hooks (ROADMAP X17) on the game's own compiled code: a `.cnut` from the
//! installed game, transcoded, patched as it loads, and run.

use bb_engine::DatScriptSource;
use squirrel::{SQVM, SqTable};
use squirrel_bb::{ModuleSystem, TimeService, install_natives};

/// The install's first archive (in `harness::STEAM_DATA_DIR`).
fn data_001() -> std::path::PathBuf {
	std::path::Path::new(bb_engine::harness::STEAM_DATA_DIR).join("data_001.dat")
}

#[test]
fn a_vanilla_function_is_patched_as_its_script_loads() {
	if !data_001().exists() {
		bb_engine::harness::skip(format!("{} not present", data_001().display()));
		return;
	}
	// `vm` drops last, after the services holding references into it.
	let mut vm = SQVM::new(2048);
	let modules = ModuleSystem::new(DatScriptSource::open([data_001()]).expect("open data_001"));
	let time = TimeService::new();
	install_natives(&mut vm);
	modules.install(&mut vm);
	time.install(&mut vm);

	vm.run_script(
		r#"
		::listed <- ::ModernEngine.Transpiler.listFunctions("scripts/tools/weak_table_ref").map(@(e) e.path);
		::calls <- 0;
		::ModernEngine.Transpiler.add("mod_test", "scripts/tools/weak_table_ref", "isNull", function( _code ) {
			// Count every call, then answer the opposite of what vanilla would.
			_code.insertBefore(0, _code.callHook(function() { ::calls++; }));
			local m = _code.matcher();
			m.find(::ModernEngine.Op.Return, { a = 1 });
			local value = m.get().b;
			m.insertBefore([{ op = ::ModernEngine.Op.Not, a = value, b = value }], true);
		});
		"#,
		"mod",
	)
	.expect("registers");
	modules.include(&vm, "scripts/tools/weak_table_ref").expect("loads");
	assert!(modules.transpiler_errors().is_empty(), "{:#?}", modules.transpiler_errors());
	vm.run_script(
		r#"
		assert(::listed.find("isNull") != null);
		assert(!WeakTableRef(null).isNull(), "patched: the opposite of vanilla");
		assert(WeakTableRef({}).isNull());
		assert(::calls == 2);
		"#,
		"check",
	)
	.expect("the patched function runs");
	let calls = SqTable::root(&vm).get::<i64>("calls");
	assert_eq!(calls, Some(2));
	modules.clear();
	time.clear();
}
