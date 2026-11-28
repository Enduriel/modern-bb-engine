//! [`GameFiles`]: the game's non-script files across the mounted archives, readable
//! from any thread.
//!
//! The renderer's texture loader reads atlases on worker threads, so this holds each
//! archive behind its own lock (reading a zip entry seeks the file). A path resolves
//! like a script: the last archive that has it wins, so a mod's copy replaces
//! vanilla's.

use std::io;
use std::path::Path;
use std::sync::Mutex;

use bb_assets::{FileSource, FileStream};

use crate::vfs::DatArchive;

/// The mounted archives, in load order.
pub struct GameFiles {
	archives: Vec<Mutex<DatArchive>>,
}

impl GameFiles {
	/// Open the archives at `paths`, mounted in the original's load order
	/// ([`crate::load_order`]: by file name; later ones override earlier ones).
	pub fn open(paths: impl IntoIterator<Item = impl AsRef<Path>>) -> io::Result<Self> {
		let mut paths: Vec<_> = paths.into_iter().collect();
		crate::load_order::sort(&mut paths);
		let archives = paths
			.into_iter()
			.map(|path| DatArchive::open(path).map(Mutex::new))
			.collect::<io::Result<_>>()?;
		Ok(GameFiles { archives })
	}

	/// The last archive that has `path`: the one whose copy is the file.
	fn holder(&self, path: &str) -> Option<&Mutex<DatArchive>> {
		self.archives.iter().rev().find(|archive| archive.lock().unwrap().contains(path))
	}

	/// The bytes of the file at `path` from the last archive that has it. `None` if
	/// none has it, or that copy doesn't read (reported): an earlier archive's is not
	/// read in its place, as for a script.
	pub fn read(&self, path: &str) -> Option<Vec<u8>> {
		self.holder(path)?.lock().unwrap().read_or_report(path)
	}

	/// Every entry path in every archive (duplicates included).
	pub fn names(&self) -> Vec<String> {
		self.archives
			.iter()
			.flat_map(|archive| archive.lock().unwrap().names())
			.collect()
	}
}

impl FileSource for GameFiles {
	fn read(&self, path: &str) -> Option<Vec<u8>> {
		GameFiles::read(self, path)
	}

	/// From the last archive that has `path` (as a read resolves it), if that one keeps it
	/// uncompressed: never an earlier archive's copy that a mod replaced.
	fn stream(&self, path: &str) -> Option<Box<dyn FileStream>> {
		let window = self.holder(path)?.lock().unwrap().stream(path)?;
		Some(Box::new(window))
	}

	/// The archive the file comes from (the last that has it, as `read` takes), and the
	/// CRC32 and size its central directory records.
	fn identity(&self, path: &str) -> Option<String> {
		let archive = self.holder(path)?.lock().unwrap();
		let (crc32, size) = archive.entry_meta(path)?;
		Some(format!("{}|{crc32:08x}|{size}", archive.path().display()))
	}
}

#[cfg(test)]
mod tests {
	use bb_assets::FileSource;

	use super::GameFiles;
	use crate::vfs::raw_zip::{self, RawEntry};

	#[test]
	fn a_copy_that_doesnt_read_is_not_replaced_by_an_earlier_archives() {
		let vanilla = raw_zip::write("files-1-vanilla", b"", &[
			RawEntry::stored("gfx/packed.png", b"vanilla"),
			RawEntry::stored("gfx/locked.png", b"vanilla"),
			RawEntry::stored("gfx/kept.png", b"vanilla"),
			RawEntry::stored("gfx/replaced.png", b"vanilla"),
		]);
		// A compression this build doesn't read, and an encrypted entry.
		let modded = raw_zip::write("files-2-mod", b"", &[
			RawEntry::stored("gfx/packed.png", b"mod").method(12),
			RawEntry::stored("gfx/locked.png", b"mod").encrypted(),
			RawEntry::stored("gfx/replaced.png", b"mod"),
		]);
		let files = GameFiles::open([&modded, &vanilla]).unwrap();
		assert_eq!(files.read("gfx/kept.png").as_deref(), Some(&b"vanilla"[..]));
		assert_eq!(files.read("gfx/replaced.png").as_deref(), Some(&b"mod"[..]));
		// The mod's copy is the file, as it is for a script: not vanilla's under it.
		for path in ["gfx/packed.png", "gfx/locked.png"] {
			assert_eq!(files.read(path), None, "{path}");
			assert!(files.stream(path).is_none(), "{path}");
		}
		// What a file is cached under names the copy a read takes, never the one under it.
		for path in ["gfx/replaced.png", "gfx/packed.png"] {
			assert!(files.identity(path).unwrap().contains("files-2-mod"), "{path}");
		}
		assert_eq!(files.identity("gfx/locked.png"), None);
		raw_zip::remove(&vanilla);
		raw_zip::remove(&modded);
	}
}
