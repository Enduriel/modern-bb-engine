//! Archives no zip tool writes: what a damaged or hostile one may hold.

use std::io::{Read, Seek, SeekFrom};

use super::DatArchive;
use super::index::Entry;
use super::raw_zip::{self, RawEntry};

#[test]
fn a_size_no_file_could_hold_is_not_reserved() {
	// 4 GB less two, the largest a 32-bit field declares; then zip64 sizes: more than the
	// allocator gives, and more than a `Vec` may ask for.
	for (i, declared) in [0xffff_fffe, 0x7fff_ffff_ffff_0000, u64::MAX].into_iter().enumerate() {
		let path = raw_zip::write(&format!("huge-{i}"), b"", &[
			RawEntry::stored("scripts/!mods_preload/a.nut", b"hello").declaring(declared),
			RawEntry::deflated("brushes/a.brush", &[7; 4096]).declaring(declared),
		]);
		let mut archive = DatArchive::open(&path).unwrap();
		assert_eq!(archive.entry_meta("brushes/a.brush").unwrap().1, declared);
		assert_eq!(archive.read("scripts/!mods_preload/a.nut").as_deref(), Some(&b"hello"[..]), "{declared:#x}");
		assert_eq!(archive.read("brushes/a.brush").as_deref(), Some(&[7; 4096][..]), "{declared:#x}");
		raw_zip::remove(&path);
	}
}

#[test]
fn an_entry_inflates_no_further_than_its_declared_size() {
	let zeros = vec![0u8; 1 << 20];
	let path = raw_zip::write("bomb", b"", &[
		RawEntry::deflated("gfx/honest.png", &zeros),
		RawEntry::deflated("gfx/bomb.png", &zeros).declaring(16),
		RawEntry::deflated("gfx/stream.png", &zeros).declaring(16).sized_after(),
	]);
	let mut archive = DatArchive::open(&path).unwrap();
	assert_eq!(archive.read("gfx/honest.png").map(|b| b.len()), Some(zeros.len()));
	assert_eq!(archive.read("gfx/bomb.png").map(|b| b.len()), None);
	assert_eq!(archive.read("gfx/stream.png").map(|b| b.len()), None);
	raw_zip::remove(&path);
}

#[test]
fn an_entry_holding_more_than_any_game_file_doesnt_read() {
	// What the cap is: well over the largest real entry, well under memory.
	assert!(super::ENTRY_MAX >= 10 * 20_000_000 && super::ENTRY_MAX <= 1 << 30);
	// An honest declaration: 1 MiB of zeros, deflated to about a kilobyte, and said to be
	// 1 MiB. Read under a smaller cap (the real one would take 256 MiB to cross), stored,
	// deflated and written as a stream alike.
	let zeros = vec![0u8; 1 << 20];
	let path = raw_zip::write("over-cap", b"", &[
		RawEntry::deflated("gfx/zeros.png", &zeros),
		RawEntry::deflated("gfx/stream.png", &zeros).sized_after(),
		RawEntry::stored("music/zeros.ogg", &zeros),
	]);
	let mut archive = DatArchive::open(&path).unwrap();
	for name in ["gfx/zeros.png", "gfx/stream.png", "music/zeros.ogg"] {
		assert_eq!(archive.read_at_most(name, 64 << 10), None, "{name}: over the cap");
		assert_eq!(archive.read_at_most(name, 1 << 20).map(|b| b.len()), Some(zeros.len()), "{name}: at the cap");
	}
	// The space reserved for one declaring 10 GB is the cap's at most, and a stored one
	// still reads in place, whatever its size.
	let entry = archive.entry("gfx/zeros.png").unwrap();
	assert!(archive.reserve_for(&Entry { size: 10 << 30, ..entry }, 64 << 10) <= 64 << 10);
	assert!(archive.stream("music/zeros.ogg").is_some());
	raw_zip::remove(&path);
}

#[test]
fn a_stream_written_entry_named_with_backslashes_reads() {
	let path = raw_zip::write("stream-backslashes", b"", &[
		RawEntry::stored("scripts\\!mods_preload\\x.nut", b"stored").sized_after(),
		RawEntry::deflated("ui\\mods\\a.css", b"deflated").sized_after(),
		RawEntry::stored("a/b.txt", b"first").sized_after(),
		RawEntry::stored("a\\b.txt", b"second").sized_after(),
		RawEntry::stored("c/d.txt", b"first").sized_after(),
		RawEntry::stored("c\\d.txt", b"second").sized_after(),
		RawEntry::stored("c/d.txt", b"third").sized_after(),
	]);
	let mut archive = DatArchive::open(&path).unwrap();
	assert_eq!(archive.names(), ["scripts/!mods_preload/x.nut", "ui/mods/a.css", "a/b.txt", "c/d.txt"]);
	assert_eq!(archive.read("scripts/!mods_preload/x.nut").as_deref(), Some(&b"stored"[..]));
	assert_eq!(archive.read("ui/mods/a.css").as_deref(), Some(&b"deflated"[..]));
	// The directory's later entry of a name is the one listed (its CRC, its size): the one read.
	assert_eq!(archive.read("a/b.txt").as_deref(), Some(&b"second"[..]));
	assert_eq!(archive.read("c/d.txt").as_deref(), Some(&b"third"[..]));
	raw_zip::remove(&path);
}

#[test]
fn an_offset_past_any_file_is_an_unreadable_entry() {
	let path = raw_zip::write("offset", b"data before the archive", &[
		RawEntry::stored("good.txt", b"good"),
		RawEntry::stored("bad.txt", b"bad").header_at(u64::MAX),
	]);
	let mut archive = DatArchive::open(&path).unwrap();
	assert_eq!(archive.read("good.txt").as_deref(), Some(&b"good"[..]));
	assert_eq!(archive.read("bad.txt"), None);
	assert!(archive.stream("bad.txt").is_none());
	raw_zip::remove(&path);
}

#[test]
fn a_stored_entry_declared_longer_than_the_file_doesnt_stream() {
	let path = raw_zip::write("window", b"", &[
		RawEntry::stored("music/honest.ogg", b"honest"),
		RawEntry::stored("music/long.ogg", b"short").declaring(u64::MAX - 8),
	]);
	let mut archive = DatArchive::open(&path).unwrap();
	let mut honest = archive.stream("music/honest.ogg").expect("inside the file");
	let mut all = Vec::new();
	honest.read_to_end(&mut all).unwrap();
	assert_eq!(all, b"honest");
	// A position past the entry reads nothing, however far.
	honest.seek(SeekFrom::Start(u64::MAX)).unwrap();
	assert_eq!(honest.read(&mut [0; 8]).unwrap(), 0);
	if let Some(mut long) = archive.stream("music/long.ogg") {
		long.seek(SeekFrom::Start(u64::MAX - 16)).unwrap();
		let _ = long.read(&mut [0; 8]);
		panic!("a window of {} bytes on a file of a few hundred", bb_assets::FileStream::len(&long));
	}
	raw_zip::remove(&path);
}

#[test]
fn an_archive_that_doesnt_open_is_named_in_the_error() {
	let good = raw_zip::bytes(b"", &[RawEntry::stored("a.txt", b"a"), RawEntry::stored("b.txt", b"b")]);
	// Empty (a download that never started), cut in its directory, and not a zip at all.
	for (name, bytes) in [("mod_empty", &[][..]), ("mod_cut", &good[..good.len() - 40]), ("mod_rar", &b"Rar!\x1a\x07\x01\x00 and so on"[..])] {
		let path = raw_zip::write_bytes(name, bytes);
		let error = DatArchive::open(&path).err().expect("no archive").to_string();
		assert!(error.contains(&path.display().to_string()), "{name}: {error}");
		raw_zip::remove(&path);
	}
	let folder = std::env::temp_dir().join(format!("bb-raw-zip-folder-{}.zip", std::process::id()));
	std::fs::create_dir_all(&folder).unwrap();
	let error = DatArchive::open(&folder).err().expect("a folder").to_string();
	assert!(error.contains(&folder.display().to_string()), "{error}");
	let _ = std::fs::remove_dir(&folder);
}
