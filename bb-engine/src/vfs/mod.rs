//! Reading Battle Brothers `.dat` archives.
//!
//! `.dat` files are plain ZIP archives (all base-game entries STORED, no
//! compression). [`DatArchive`] opens one and reads entries by their archive path
//! (e.g. `scripts/ai/tactical/agent.cnut`). The mod-overlay / file-replacement
//! layer (multiple archives + loose mod `.zip`s, later entries shadowing earlier)
//! will build on top of this.
//!
//! An archive is parsed once per process ([`opened`]): every opener of the same file
//! shares its index.

mod central_dir;
mod cp437;
mod dos_time;
mod entry_window;
mod index;
mod opened;
#[cfg(test)]
pub(crate) mod raw_zip;
mod shared_file;
#[cfg(test)]
mod tests;

use std::collections::HashSet;
use std::io::{self, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use zip::ZipArchive;

pub use entry_window::EntryWindow;
use index::{Entry, Index};
use shared_file::SharedFile;

/// A local file header's signature, and its fixed size.
const LOCAL: u32 = 0x0403_4b50;
const LOCAL_SIZE: u64 = 30;

/// The compression method of a deflated entry.
const DEFLATED: u16 = 8;
/// The most deflate expands its input by: a match copies up to 258 bytes and takes at
/// least 2 bits (one for its length's code, one for its distance's), so no byte of a
/// stream makes more than 4 × 258 bytes.
const DEFLATE_MAX_RATIO: u64 = 1032;

/// The most an entry read whole may hold: one that holds more doesn't read. A
/// directory may honestly declare an entry of any size, and a few MB deflated make GBs
/// (10 MB of a zip inflate to 10 GB of zeros), which reading whole would take from
/// memory until the process is killed. The largest entry in the game's own archives is
/// under 20 MB (`music/worldmap_07.ogg`, 19.7 MB; `gfx/entity_0.png` is 19.2 MB) and the
/// largest in a large mod corpus under 5 MB (2026-11-27), so 256 MiB is over ten times
/// any real one. An entry read in place ([`DatArchive::stream`], the long sounds) has no
/// such cap: it takes no memory.
const ENTRY_MAX: u64 = 256 << 20;

/// Where the `zip` crate has the entry our index lists as `name`, with its local header
/// at `header`. The crate keys its entries by their names as the archive writes them,
/// where ours reads a backslash as a slash (and keeps the later entry of names that
/// then read the same), so the entry is found by its header among those whose name
/// reads as `name`.
fn stored_index(whole: &mut ZipArchive<SharedFile>, name: &str, header: u64) -> Option<usize> {
	let reads_as_name = |stored: &str| stored.len() == name.len() && stored.bytes().zip(name.bytes()).all(|(s, n)| s == n || (s == b'\\' && n == b'/'));
	let named: Vec<usize> = whole.file_names().enumerate().filter(|(_, stored)| reads_as_name(stored)).map(|(i, _)| i).collect();
	named.into_iter().find(|&i| whole.by_index_raw(i).is_ok_and(|e| e.header_start() == header))
}

/// A single opened `.dat` (ZIP) archive.
pub struct DatArchive {
	index: Arc<Index>,
	/// The archive's file: entries are read from it at their offsets.
	file: SharedFile,
	path: PathBuf,
	/// The `zip` crate's reading of the archive, for an entry whose sizes come only after
	/// its data (rare: a zip written as a stream), opened when one is first read.
	whole: Option<ZipArchive<SharedFile>>,
	/// The entries [`read_or_report`](Self::read_or_report) has logged: a texture is
	/// asked for again whenever it is drawn. Per opened archive, so a boot that opens
	/// the archives again (into a new log) logs them again.
	reported: HashSet<String>,
}

impl DatArchive {
	/// Open the archive at `path`. Reads only the central directory up front;
	/// entries are read on demand (so a multi-GB `data_001.dat` is not loaded
	/// whole). An error names the file: what a player is shown when a mod's zip is
	/// damaged is which one to remove.
	pub fn open(path: impl AsRef<Path>) -> io::Result<Self> {
		let path = path.as_ref().to_path_buf();
		let (index, file) = opened::open(&path).map_err(|e| io::Error::new(e.kind(), format!("{}: {e}", path.display())))?;
		Ok(DatArchive { index, file, path, whole: None, reported: HashSet::new() })
	}

	/// The path the archive was opened from.
	pub fn path(&self) -> &Path {
		&self.path
	}

	/// The entry at `name`, if it's there and can be read (not encrypted).
	fn entry(&self, name: &str) -> Option<Entry> {
		self.index.get(name).filter(|e| !e.encrypted()).copied()
	}

	/// The CRC32 and uncompressed size the central directory records for `name`, or
	/// `None` if there is no such entry. Reads no entry data.
	pub fn entry_meta(&self, name: &str) -> Option<(u32, u64)> {
		let entry = self.entry(name)?;
		Some((entry.crc32, entry.size))
	}

	/// When the entry at `name` was last modified, as Unix seconds: its directory's MS-DOS
	/// time read as local time, as the original reads it. `None` if there's no such entry.
	pub fn modified(&self, name: &str) -> Option<i64> {
		dos_time::to_unix(self.entry(name)?.modified)
	}

	/// The full bytes of the entry at `name`, or `None` if there is no such entry (or it
	/// doesn't read: its CRC is checked, it holds no more than the directory declares, and
	/// no more than [`ENTRY_MAX`]).
	pub fn read(&mut self, name: &str) -> Option<Vec<u8>> {
		self.read_at_most(name, ENTRY_MAX)
	}

	/// [`read`](Self::read), with an entry holding more than `most` bytes not reading.
	fn read_at_most(&mut self, name: &str, most: u64) -> Option<Vec<u8>> {
		let entry = self.entry(name)?;
		let most = entry.size.min(most);
		let mut bytes = Vec::new();
		bytes.try_reserve_exact(self.reserve_for(&entry, most)).ok()?;
		// Read one byte past the size: reading to the data's end is what has the `zip`
		// crate check the CRC, and data that goes on past the declared size isn't the
		// entry the directory lists (a deflate stream can make 1 GB out of 1 MB).
		let limit = most.saturating_add(1);
		if entry.sized_after() {
			if self.whole.is_none() {
				self.whole = Some(ZipArchive::new(self.file.clone()).ok()?);
			}
			let whole = self.whole.as_mut()?;
			let at = stored_index(whole, name, entry.header)?;
			whole.by_index(at).ok()?.take(limit).read_to_end(&mut bytes).ok()?;
		} else {
			// The `zip` crate reads the entry from its local header: its compression, its CRC.
			let mut file = self.file.clone();
			file.seek(SeekFrom::Start(entry.header)).ok()?;
			zip::read::read_zipfile_from_stream(&mut file).ok()??.take(limit).read_to_end(&mut bytes).ok()?;
		}
		(bytes.len() as u64 <= most).then_some(bytes)
	}

	/// How many bytes to reserve before reading `entry`, which may hold at most `most`
	/// (no more than its declared size): that, which a sound entry holds exactly, but
	/// never more than its data could make. A directory can declare any size (up to
	/// 2^64 - 1 with zip64) whatever the file holds; the data is at most the compressed
	/// size, itself at most the file, and inflates to at most [`DEFLATE_MAX_RATIO`] times
	/// that.
	fn reserve_for(&self, entry: &Entry, most: u64) -> usize {
		let data = entry.compressed.min(self.file.len());
		let made = if entry.method == DEFLATED { data.saturating_mul(DEFLATE_MAX_RATIO) } else { data };
		// More than the address space is more than can be reserved: the read fails there.
		usize::try_from(most.min(made)).unwrap_or(usize::MAX)
	}

	/// Where the entry's data starts: after its local header and that header's name and
	/// extra field (which needn't match the directory's).
	fn data_start(&self, entry: &Entry) -> Option<u64> {
		let mut header = [0u8; LOCAL_SIZE as usize];
		let mut file = self.file.clone();
		file.seek(SeekFrom::Start(entry.header)).ok()?;
		file.read_exact(&mut header).ok()?;
		if u32::from_le_bytes(header[..4].try_into().ok()?) != LOCAL {
			return None;
		}
		let name = u64::from(u16::from_le_bytes([header[26], header[27]]));
		let extra = u64::from(u16::from_le_bytes([header[28], header[29]]));
		Some(entry.header + LOCAL_SIZE + name + extra)
	}

	/// Whether `size` bytes from `start` are all inside the file.
	fn holds(&self, start: u64, size: u64) -> bool {
		start.checked_add(size).is_some_and(|end| end <= self.file.len())
	}

	/// The entry at `name` to read in place, if the archive stores it uncompressed (all of
	/// vanilla's entries; a mod's zip may compress its files). `None` if there's no such
	/// entry, it's compressed, or the file ends before the size its directory declares
	/// (the window's length is that size: what a decoder takes the file's to be).
	pub fn stream(&mut self, name: &str) -> Option<EntryWindow> {
		let entry = self.entry(name).filter(|e| e.method == 0)?;
		let start = self.data_start(&entry)?;
		self.holds(start, entry.size).then(|| EntryWindow::new(self.file.clone(), start, entry.size))
	}

	/// [`read`](Self::read), logging an entry the archive has and that doesn't read as an
	/// error (to log.html and stderr), naming it and this archive, the first time.
	pub fn read_or_report(&mut self, name: &str) -> Option<Vec<u8>> {
		let bytes = self.read(name);
		if bytes.is_none() && self.contains(name) && self.reported.insert(name.to_string()) {
			crate::unreadable::log(name, &self.path);
		}
		bytes
	}

	/// Whether the archive has an entry at `name`.
	pub fn contains(&self, name: &str) -> bool {
		self.index.get(name).is_some()
	}

	/// Number of entries in the archive.
	pub fn len(&self) -> usize {
		self.index.len()
	}

	/// Whether the archive has no entries.
	pub fn is_empty(&self) -> bool {
		self.index.len() == 0
	}

	/// Every entry path in the archive.
	pub fn names(&self) -> Vec<String> {
		self.index.names().map(str::to_owned).collect()
	}
}
