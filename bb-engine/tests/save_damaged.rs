//! A damaged or hostile save fails its load with a script error out of `World.load`,
//! which the game goes on from: saves are shared between players, so a file's bytes
//! are never to be trusted. Each file here is small, written out by hand from the
//! original's layout, and once ended the process instead (an index past the end of an
//! empty tile list; a stack overflow).
//!
//! Skips without the Steam install.

use std::path::{Path, PathBuf};

use bb_engine::{harness, tactical_player as player};

/// A folder of its own for the test's saves, removed again by `Drop`.
struct Folder(PathBuf);

impl Drop for Folder {
	fn drop(&mut self) {
		let _ = std::fs::remove_dir_all(&self.0);
	}
}

/// A file in the original's container (version 65, no metadata) around `body`.
fn container(label: &str, body: &[u8]) -> Vec<u8> {
	let mut out = vec![0xbb, 0, 2];
	out.extend_from_slice(&65u32.to_le_bytes());
	out.extend_from_slice(&1_760_000_000u64.to_le_bytes());
	out.extend_from_slice(&1_760_000_000u64.to_le_bytes());
	out.extend_from_slice(&(label.len() as u16).to_le_bytes());
	out.extend_from_slice(label.as_bytes());
	out.extend_from_slice(&0u16.to_le_bytes());
	out.extend_from_slice(&[0xbb, 0]);
	out.extend_from_slice(body);
	out
}

/// A campaign's body up to its scene's grid: the virtual time and the scene's header.
fn scene_start() -> Vec<u8> {
	let mut out = 0f64.to_le_bytes().to_vec();
	out.extend_from_slice(&0xb00b_b00bu32.to_le_bytes());
	out.extend_from_slice(&6u16.to_le_bytes());
	out.extend_from_slice(&41u32.to_le_bytes());
	// No name; white ambient light at full saturation; five unnamed fields.
	out.extend_from_slice(&0u16.to_le_bytes());
	out.extend_from_slice(&[0xff; 4]);
	out.extend_from_slice(&1f32.to_le_bytes());
	out.extend_from_slice(&[0; 4 + 12 + 8]);
	out
}

/// A save whose map is `width` x `height` with no tiles, and no layers.
fn grid_save(label: &str, width: i32, height: i32) -> Vec<u8> {
	let mut body = scene_start();
	body.push(1);
	for v in [0, 2, width, height] {
		body.extend_from_slice(&v.to_le_bytes());
	}
	// The application data's id, no free objects, no layers, the scene's end.
	body.extend_from_slice(&1u32.to_le_bytes());
	body.extend_from_slice(&0u16.to_le_bytes());
	body.push(0);
	body.extend_from_slice(&0u32.to_le_bytes());
	container(label, &body)
}

/// A save with no map and one entity layer, whose one entity has a child, which has a
/// child, `depth` deep.
fn nested_children_save(label: &str, depth: usize) -> Vec<u8> {
	let mut body = scene_start();
	body.push(0);
	body.extend_from_slice(&1u32.to_le_bytes());
	body.extend_from_slice(&0u16.to_le_bytes());
	body.push(1);
	// The layer: `detail`, a quadtree that is saved, with one entity.
	body.extend_from_slice(&0u32.to_le_bytes());
	body.extend_from_slice(&6u16.to_le_bytes());
	body.extend_from_slice(b"detail");
	body.extend_from_slice(&bb_assets::name_hash(b"QuadTreeEntityLayer").to_le_bytes());
	body.extend_from_slice(&4u32.to_le_bytes());
	body.push(8);
	body.extend_from_slice(&[0; 16]);
	body.extend_from_slice(&1u32.to_le_bytes());
	for level in 0..=depth {
		// A class that saves nothing of its own; the record every entity starts with
		// (its flags: in a scene, saved, with its children); its child count.
		body.extend_from_slice(&bb_assets::name_hash(b"Lines").to_le_bytes());
		body.extend_from_slice(&[0; 24]);
		body.extend_from_slice(&0xc01u32.to_le_bytes());
		body.extend_from_slice(&[0; 4]);
		body.push(u8::from(level < depth));
	}
	body.extend_from_slice(&0u32.to_le_bytes());
	container(label, &body)
}

/// A save with no map and one terrain layer, which has a nested layer, which has a
/// nested layer, `depth` deep.
fn nested_layers_save(label: &str, depth: usize) -> Vec<u8> {
	let mut body = scene_start();
	body.push(0);
	body.extend_from_slice(&1u32.to_le_bytes());
	body.extend_from_slice(&0u16.to_le_bytes());
	body.push(1);
	body.extend_from_slice(&0u32.to_le_bytes());
	body.extend_from_slice(&5u16.to_le_bytes());
	body.extend_from_slice(b"tiles");
	for level in 0..=depth {
		// A terrain layer that is saved with its content: the hex metrics, two unnamed
		// fields, no mask, no tiles (the scene has no map), its nested layers.
		body.extend_from_slice(&bb_assets::name_hash(b"HexTileLayer").to_le_bytes());
		body.extend_from_slice(&12u32.to_le_bytes());
		body.extend_from_slice(&[0; 24 + 8]);
		body.extend_from_slice(&0u16.to_le_bytes());
		body.push(u8::from(level < depth));
	}
	body.extend_from_slice(&0u32.to_le_bytes());
	container(label, &body)
}

#[test]
fn a_damaged_save_fails_its_load_and_the_game_goes_on() {
	if !Path::new(harness::STEAM_DATA_DIR).exists() {
		bb_engine::harness::skip("no Steam install");
		return;
	}
	let folder = Folder(std::env::temp_dir().join(format!("bb-save-damaged-{}", std::process::id())));
	let _ = std::fs::remove_dir_all(&folder.0);
	std::fs::create_dir_all(&folder.0).expect("the saves folder");

	let engine = harness::open_install(Path::new(harness::STEAM_DATA_DIR)).expect("open install");
	engine.saves().set_directory(folder.0.clone());
	harness::boot_menu(&engine).expect("boot the menu");

	let saves: [(&str, Vec<u8>, &str); 6] = [
		("bb_probe_negative_map", grid_save("bb_probe_negative_map", -1, -1), "map"),
		("bb_probe_wrapping_map", grid_save("bb_probe_wrapping_map", 65536, 65536), "map"),
		("bb_probe_no_tiles", grid_save("bb_probe_no_tiles", 140, 170), "map"),
		// 200,000 levels in 8 MB, about a save's size.
		("bb_probe_children", nested_children_save("bb_probe_children", 200_000), "nested"),
		("bb_probe_layers", nested_layers_save("bb_probe_layers", 200_000), "nested"),
		("bb_probe_cut_short", grid_save("bb_probe_cut_short", 0, 0)[..60].to_vec(), "ends early"),
	];
	for (name, bytes, expected) in saves {
		std::fs::write(folder.0.join(format!("{name}.sav")), bytes).expect("write the save");
		assert_eq!(player::eval_i64(&engine, &format!("::World.canLoad(\"{name}\") ? 1 : 0")).unwrap(), Some(1), "{name} is there");
		let error = engine
			.run_script(&format!("::World.load(\"{name}\");"), "load")
			.expect_err(&format!("{name} loaded"));
		assert!(error.contains(expected), "{name}: {error}");
		// The game is still there, and another load may be asked for.
		assert_eq!(player::eval_i64(&engine, &format!("::World.canLoad(\"{name}\") ? 1 : 0")).unwrap(), Some(1), "{name}: no load left running");
		harness::run_frame(&engine, 1000.0 / 60.0).unwrap_or_else(|e| panic!("a frame after {name}: {e}"));
	}
}
