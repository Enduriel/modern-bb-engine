//! The bytecode model transpiler hooks work on (`squirrel::bytecode`, ROADMAP X17),
//! over every compiled script the game ships: decoding then encoding gives back the
//! same bytes, and every function the listing names resolves to itself.

use bb_engine::{DatArchive, transcode_cnut};
use squirrel::bytecode::{FunctionPath, decode, encode, list_functions};

/// The install's first archive (in `harness::STEAM_DATA_DIR`).
fn data_001() -> std::path::PathBuf {
	std::path::Path::new(bb_engine::harness::STEAM_DATA_DIR).join("data_001.dat")
}

/// Every `.cnut` in data_001, transcoded to this VM's format.
fn vanilla_scripts() -> Option<Vec<(String, Vec<u8>)>> {
	if !data_001().exists() {
		bb_engine::harness::skip(format!("{} not present", data_001().display()));
		return None;
	}
	let mut archive = DatArchive::open(data_001()).expect("open data_001.dat");
	let names: Vec<String> = archive.names().into_iter().filter(|n| n.ends_with(".cnut")).collect();
	assert!(names.len() > 3000, "expected ~3071 cnut files, got {}", names.len());
	Some(
		names
			.into_iter()
			.map(|name| {
				let bytes = transcode_cnut(&archive.read(&name).expect("read")).expect("transcode");
				(name, bytes)
			})
			.collect(),
	)
}

#[test]
fn every_vanilla_script_decodes_and_encodes_back_to_the_same_bytes() {
	let Some(scripts) = vanilla_scripts() else { return };
	let mut functions = 0;
	for (name, bytes) in &scripts {
		let root = decode(bytes).unwrap_or_else(|e| panic!("{name}: {e}"));
		assert!(encode(&root) == *bytes, "{name}: re-encoded differently");
		for entry in list_functions(&root) {
			let path = FunctionPath::parse(&entry.path).unwrap_or_else(|e| panic!("{name}: {e}"));
			let f = path.resolve(&root).unwrap_or_else(|e| panic!("{name}: {e}"));
			assert_eq!((f.first_line(), f.name_text()), (entry.line, entry.name.clone()), "{name}: {}", entry.path);
			functions += 1;
		}
	}
	assert!(functions > 20_000, "only {functions} functions listed");
}
