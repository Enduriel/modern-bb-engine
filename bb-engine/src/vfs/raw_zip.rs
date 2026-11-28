//! Zips written by hand, for tests: every field of an entry as the test says, what no zip
//! tool writes included (a size its data doesn't have, an offset outside the file).

use std::io::{Cursor, Read, Write};
use std::path::{Path, PathBuf};

use zip::CompressionMethod;
use zip::write::SimpleFileOptions;

const SIZES_AFTER: u16 = 1 << 3;

/// One entry: its data as the archive holds it, and what its headers say of it.
pub(crate) struct RawEntry {
	name: Vec<u8>,
	flags: u16,
	method: u16,
	crc32: u32,
	/// The data as the archive holds it (deflated, for method 8).
	data: Vec<u8>,
	/// The data's size uncompressed.
	real_size: u64,
	/// The size the directory declares.
	size: u64,
	/// The local header's offset the directory declares, if not the entry's own.
	header: Option<u64>,
}

impl RawEntry {
	/// An entry holding `bytes` uncompressed.
	pub(crate) fn stored(name: &str, bytes: &[u8]) -> RawEntry {
		let (_, crc32) = deflate(bytes);
		RawEntry {
			name: name.as_bytes().to_vec(),
			flags: 0,
			method: 0,
			crc32,
			data: bytes.to_vec(),
			real_size: bytes.len() as u64,
			size: bytes.len() as u64,
			header: None,
		}
	}

	/// An entry holding `bytes` deflated.
	pub(crate) fn deflated(name: &str, bytes: &[u8]) -> RawEntry {
		let (data, crc32) = deflate(bytes);
		RawEntry { method: 8, data, crc32, ..RawEntry::stored(name, bytes) }
	}

	/// The directory says the entry is `size` bytes uncompressed (through a zip64 field
	/// from 0xffffffff up).
	pub(crate) fn declaring(mut self, size: u64) -> RawEntry {
		self.size = size;
		self
	}

	/// The directory says the entry's local header is at `offset`.
	pub(crate) fn header_at(mut self, offset: u64) -> RawEntry {
		self.header = Some(offset);
		self
	}

	/// The directory names another compression method than the data's.
	pub(crate) fn method(mut self, method: u16) -> RawEntry {
		self.method = method;
		self
	}

	/// Marked as encrypted (the data is left as it is).
	pub(crate) fn encrypted(mut self) -> RawEntry {
		self.flags |= 1;
		self
	}

	/// Written as a stream: the local header has no sizes, they follow the data.
	pub(crate) fn sized_after(mut self) -> RawEntry {
		self.flags |= SIZES_AFTER;
		self
	}
}

/// `bytes` deflated and their CRC32, as the `zip` crate writes them.
fn deflate(bytes: &[u8]) -> (Vec<u8>, u32) {
	let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
	zip.start_file("x", SimpleFileOptions::default().compression_method(CompressionMethod::Deflated)).unwrap();
	zip.write_all(bytes).unwrap();
	let mut archive = zip::ZipArchive::new(zip.finish().unwrap()).unwrap();
	let mut entry = archive.by_index_raw(0).unwrap();
	let mut data = Vec::new();
	entry.read_to_end(&mut data).unwrap();
	(data, entry.crc32())
}

fn u16le(out: &mut Vec<u8>, v: u16) {
	out.extend_from_slice(&v.to_le_bytes());
}

fn u32le(out: &mut Vec<u8>, v: u32) {
	out.extend_from_slice(&v.to_le_bytes());
}

/// A 32-bit field: `v`, or 0xffffffff with `v` added to the zip64 field's values.
fn u32_or_zip64(out: &mut Vec<u8>, v: u64, zip64: &mut Vec<u64>) {
	match u32::try_from(v) {
		Ok(v) if v != u32::MAX => u32le(out, v),
		_ => {
			u32le(out, u32::MAX);
			zip64.push(v);
		}
	}
}

/// The bytes of a zip of `entries`, after `prefix` (data before the archive, as a
/// self-extractor has).
pub(crate) fn bytes(prefix: &[u8], entries: &[RawEntry]) -> Vec<u8> {
	let mut out = prefix.to_vec();
	let mut headers = Vec::new();
	for e in entries {
		headers.push((out.len() - prefix.len()) as u64);
		let after = e.flags & SIZES_AFTER != 0;
		u32le(&mut out, 0x0403_4b50);
		u16le(&mut out, 20);
		u16le(&mut out, e.flags);
		u16le(&mut out, e.method);
		u16le(&mut out, 0);
		u16le(&mut out, 0x21);
		u32le(&mut out, if after { 0 } else { e.crc32 });
		u32le(&mut out, if after { 0 } else { e.data.len() as u32 });
		u32le(&mut out, if after { 0 } else { e.real_size as u32 });
		u16le(&mut out, e.name.len() as u16);
		u16le(&mut out, 0);
		out.extend_from_slice(&e.name);
		out.extend_from_slice(&e.data);
		if after {
			u32le(&mut out, 0x0807_4b50);
			u32le(&mut out, e.crc32);
			u32le(&mut out, e.data.len() as u32);
			u32le(&mut out, e.real_size as u32);
		}
	}
	let dir_at = out.len() - prefix.len();
	for (e, at) in entries.iter().zip(headers) {
		let mut zip64 = Vec::new();
		let mut record = Vec::new();
		u32le(&mut record, 0x0201_4b50);
		u16le(&mut record, 45);
		u16le(&mut record, 45);
		u16le(&mut record, e.flags);
		u16le(&mut record, e.method);
		u16le(&mut record, 0);
		u16le(&mut record, 0x21);
		u32le(&mut record, e.crc32);
		// The zip64 field's order: size, compressed size, offset.
		let mut sizes = Vec::new();
		u32_or_zip64(&mut sizes, e.size, &mut zip64);
		u32le(&mut record, e.data.len() as u32);
		record.extend_from_slice(&sizes);
		u16le(&mut record, e.name.len() as u16);
		let mut offset = Vec::new();
		u32_or_zip64(&mut offset, e.header.unwrap_or(at), &mut zip64);
		u16le(&mut record, if zip64.is_empty() { 0 } else { 4 + 8 * zip64.len() as u16 });
		u16le(&mut record, 0);
		u16le(&mut record, 0);
		u16le(&mut record, 0);
		u32le(&mut record, 0);
		record.extend_from_slice(&offset);
		record.extend_from_slice(&e.name);
		if !zip64.is_empty() {
			u16le(&mut record, 1);
			u16le(&mut record, 8 * zip64.len() as u16);
			for v in zip64 {
				record.extend_from_slice(&v.to_le_bytes());
			}
		}
		out.extend_from_slice(&record);
	}
	let dir_len = out.len() - prefix.len() - dir_at;
	u32le(&mut out, 0x0605_4b50);
	u16le(&mut out, 0);
	u16le(&mut out, 0);
	u16le(&mut out, entries.len() as u16);
	u16le(&mut out, entries.len() as u16);
	u32le(&mut out, dir_len as u32);
	u32le(&mut out, dir_at as u32);
	u16le(&mut out, 0);
	out
}

/// A zip of `entries` in the temp dir, named after `name`.
pub(crate) fn write(name: &str, prefix: &[u8], entries: &[RawEntry]) -> PathBuf {
	write_bytes(name, &bytes(prefix, entries))
}

/// A file of `bytes` in the temp dir, named after `name` as a zip.
pub(crate) fn write_bytes(name: &str, bytes: &[u8]) -> PathBuf {
	let path = std::env::temp_dir().join(format!("bb-raw-zip-{name}-{}.zip", std::process::id()));
	std::fs::write(&path, bytes).unwrap();
	path
}

/// Delete a zip [`write`] made.
pub(crate) fn remove(path: &Path) {
	let _ = std::fs::remove_file(path);
}
