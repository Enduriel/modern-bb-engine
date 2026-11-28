//! A panic in a native function that a script catches (a mod's `try { } catch`) still
//! leaves a line in log.html (`bb_app::logs`): an error, with the panic's message and
//! where it came from, not the critical line of a crash.

use std::path::Path;

use squirrel::{SQVM, SqTable};

#[test]
fn a_caught_native_panic_is_in_the_log() {
	let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("native-panic-log-{}", std::process::id()));
	let _ = std::fs::remove_dir_all(&dir);
	let logs = bb_app::logs::Logs::start(&dir).unwrap();
	let mut vm = SQVM::new(1024);
	vm.register("boom", || -> i64 { panic!("the tile is gone") });
	vm.run_script("try { boom(); ::caught <- \"none\"; } catch (e) { ::caught <- e; }", "mod").expect("the script catches it");
	let caught = SqTable::root(&vm).get::<String>("caught").expect("::caught");
	assert!(caught.contains("the tile is gone"), "{caught}");
	drop(vm);
	logs.close(None);

	let text = std::fs::read_to_string(dir.join("log.html")).unwrap();
	let row = text.split("<div class=\"row ").find(|r| r.contains("the tile is gone")).unwrap_or_else(|| panic!("no row for the panic in {text}"));
	assert!(row.starts_with("error\""), "an error row: {row}");
	assert!(row.contains("A native function panicked at ") && row.contains("native_panic_log.rs:"), "{row}");
	assert!(!text.contains("A critical error occured"), "not a crash: {text}");
	std::fs::remove_dir_all(&dir).unwrap();
}
