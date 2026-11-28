//! A damaged or hostile save fails its load with a script error out of `World.load`,
//! which the game goes on from: saves are shared between players, so a file's bytes
//! are never to be trusted. Each file here is small, written out by hand from the
//! original's layout, and once ended the process instead (an index past the end of an
//! empty tile list).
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

	let saves: [(&str, Vec<u8>, &str); 4] = [
		("bb_probe_negative_map", grid_save("bb_probe_negative_map", -1, -1), "map"),
		("bb_probe_wrapping_map", grid_save("bb_probe_wrapping_map", 65536, 65536), "map"),
		("bb_probe_no_tiles", grid_save("bb_probe_no_tiles", 140, 170), "map"),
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
