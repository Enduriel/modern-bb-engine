//! Reading and writing the closure stream, mirroring `SQClosure::Save`/`Load` and
//! `SQFunctionProto::Save`/`Load` in the VM (`sqobject.cpp`). All numbers are
//! little-endian; `SQInteger`, `SQUnsignedInteger` and `SQFloat` are 8 bytes, the
//! tags 4, `bool` 1.

use std::fmt;

use super::constant::{Constant, ConstantKind};
use super::proto::{FunctionProto, LineInfo, LocalVarInfo, OuterValue, RawInstruction};

/// `SQ_BYTECODE_STREAM_TAG`, the stream's first two bytes.
const STREAM_TAG: u16 = 0xFAFA;
const fn tag(s: &[u8; 4]) -> u32 {
	(s[0] as u32) << 24 | (s[1] as u32) << 16 | (s[2] as u32) << 8 | s[3] as u32
}
const HEAD: u32 = tag(b"SQIR");
const PART: u32 = tag(b"PART");
const TAIL: u32 = tag(b"TAIL");
/// The width tags after `HEAD`: `sizeof(SQChar)`, `sizeof(SQInteger)`, `sizeof(SQFloat)`.
const WIDTHS: [u32; 3] = [1, 8, 8];

/// Why a stream could not be decoded.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DecodeError {
	/// The byte offset it stopped at.
	pub offset: usize,
	pub message: String,
}

impl fmt::Display for DecodeError {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		write!(f, "bad closure stream at byte {}: {}", self.offset, self.message)
	}
}

impl std::error::Error for DecodeError {}

/// Decode a closure stream (as `SqStrongRef::write_closure` writes it, or a
/// transcoded `.cnut`) into its top-level function.
pub fn decode(bytes: &[u8]) -> Result<FunctionProto, DecodeError> {
	let mut r = Reader { bytes, pos: 0 };
	if r.u16()? != STREAM_TAG {
		return Err(r.error("not a closure stream"));
	}
	r.expect_tag(HEAD, "SQIR")?;
	for width in WIDTHS {
		r.expect_tag(width, "the VM's value widths (1/8/8)")?;
	}
	let proto = read_proto(&mut r, 0)?;
	r.expect_tag(TAIL, "TAIL")?;
	if r.pos != bytes.len() {
		return Err(r.error("bytes after the stream's end"));
	}
	Ok(proto)
}

/// Encode a function as a closure stream that `SQVM::load_closure` reads.
pub fn encode(proto: &FunctionProto) -> Vec<u8> {
	let mut w = Writer(Vec::new());
	w.0.extend_from_slice(&STREAM_TAG.to_le_bytes());
	w.u32(HEAD);
	for width in WIDTHS {
		w.u32(width);
	}
	write_proto(&mut w, proto);
	w.u32(TAIL);
	w.0
}

struct Reader<'a> {
	bytes: &'a [u8],
	pos: usize,
}

impl Reader<'_> {
	fn error(&self, message: impl Into<String>) -> DecodeError {
		DecodeError { offset: self.pos, message: message.into() }
	}

	fn take(&mut self, n: usize) -> Result<&[u8], DecodeError> {
		let end = self.pos.checked_add(n).filter(|&end| end <= self.bytes.len()).ok_or_else(|| self.error("truncated"))?;
		let out = &self.bytes[self.pos..end];
		self.pos = end;
		Ok(out)
	}

	fn array<const N: usize>(&mut self) -> Result<[u8; N], DecodeError> {
		Ok(self.take(N)?.try_into().expect("take returns N bytes"))
	}

	fn u8(&mut self) -> Result<u8, DecodeError> {
		Ok(self.take(1)?[0])
	}

	fn u16(&mut self) -> Result<u16, DecodeError> {
		Ok(u16::from_le_bytes(self.array()?))
	}

	fn u32(&mut self) -> Result<u32, DecodeError> {
		Ok(u32::from_le_bytes(self.array()?))
	}

	fn i64(&mut self) -> Result<i64, DecodeError> {
		Ok(i64::from_le_bytes(self.array()?))
	}

	fn u64(&mut self) -> Result<u64, DecodeError> {
		Ok(u64::from_le_bytes(self.array()?))
	}

	fn expect_tag(&mut self, want: u32, what: &str) -> Result<(), DecodeError> {
		let at = self.pos;
		if self.u32()? != want {
			return Err(DecodeError { offset: at, message: format!("expected {what}") });
		}
		Ok(())
	}

	/// A count of items each at least `min_size` bytes long: non-negative and no
	/// more than the bytes left could hold, so a corrupt count can't allocate much.
	fn count(&mut self, min_size: usize) -> Result<usize, DecodeError> {
		let at = self.pos;
		let n = self.i64()?;
		let left = (self.bytes.len() - self.pos) / min_size.max(1);
		usize::try_from(n)
			.ok()
			.filter(|&n| n <= left)
			.ok_or(DecodeError { offset: at, message: format!("bad count {n}") })
	}

	fn constant(&mut self) -> Result<Constant, DecodeError> {
		let at = self.pos;
		let tag = self.u32()?;
		let kind = Constant::kind_of_tag(tag)
			.ok_or(DecodeError { offset: at, message: format!("unknown value type {tag:#x}") })?;
		Ok(match kind {
			ConstantKind::Null => Constant::Null,
			ConstantKind::Integer => Constant::Integer(self.i64()?),
			ConstantKind::Float => Constant::Float(f64::from_le_bytes(self.array()?)),
			ConstantKind::Bool => match self.i64()? {
				0 => Constant::Bool(false),
				1 => Constant::Bool(true),
				other => return Err(DecodeError { offset: at, message: format!("bool value {other}") }),
			},
			ConstantKind::String => {
				let len = self.count(1)?;
				Constant::String(self.take(len)?.to_vec())
			}
		})
	}
}

/// How deep functions may nest in a stream: far past anything written by hand (each
/// level is a function declared inside another), and a bound on the decoder's (and the
/// VM loader's) own recursion.
pub const MAX_NESTING: usize = 200;

fn read_proto(r: &mut Reader, depth: usize) -> Result<FunctionProto, DecodeError> {
	if depth > MAX_NESTING {
		return Err(r.error(format!("functions nested deeper than {MAX_NESTING}")));
	}
	r.expect_tag(PART, "PART")?;
	let source_name = r.constant()?;
	let name = r.constant()?;
	r.expect_tag(PART, "PART")?;
	// The smallest each item can be in the stream: a value is a 4-byte tag.
	let n_literals = r.count(4)?;
	let n_parameters = r.count(4)?;
	let n_outers = r.count(16)?;
	let n_locals = r.count(28)?;
	let n_lines = r.count(16)?;
	let n_defaults = r.count(8)?;
	let n_instructions = r.count(8)?;
	let n_functions = r.count(4)?;

	r.expect_tag(PART, "PART")?;
	let literals = (0..n_literals).map(|_| r.constant()).collect::<Result<_, _>>()?;
	r.expect_tag(PART, "PART")?;
	let parameters = (0..n_parameters).map(|_| r.constant()).collect::<Result<_, _>>()?;
	r.expect_tag(PART, "PART")?;
	let outer_values = (0..n_outers)
		.map(|_| Ok(OuterValue { kind: r.u64()?, src: r.constant()?, name: r.constant()? }))
		.collect::<Result<_, DecodeError>>()?;
	r.expect_tag(PART, "PART")?;
	let locals = (0..n_locals)
		.map(|_| Ok(LocalVarInfo { name: r.constant()?, pos: r.u64()?, start_op: r.u64()?, end_op: r.u64()? }))
		.collect::<Result<_, DecodeError>>()?;
	r.expect_tag(PART, "PART")?;
	let lines = (0..n_lines)
		.map(|_| Ok(LineInfo { line: r.i64()?, op: r.i64()? }))
		.collect::<Result<_, DecodeError>>()?;
	r.expect_tag(PART, "PART")?;
	let default_params = (0..n_defaults).map(|_| r.i64()).collect::<Result<_, _>>()?;
	r.expect_tag(PART, "PART")?;
	let instructions = (0..n_instructions)
		.map(|_| {
			let arg1 = i32::from_le_bytes(r.array()?);
			Ok(RawInstruction { arg1, op: r.u8()?, arg0: r.u8()?, arg2: r.u8()?, arg3: r.u8()? })
		})
		.collect::<Result<_, DecodeError>>()?;
	r.expect_tag(PART, "PART")?;
	let functions = (0..n_functions).map(|_| read_proto(r, depth + 1)).collect::<Result<_, _>>()?;
	let stack_size = r.i64()?;
	let generator = match r.u8()? {
		0 => false,
		1 => true,
		other => return Err(r.error(format!("generator flag {other}"))),
	};
	let var_params = r.i64()?;
	Ok(FunctionProto {
		source_name,
		name,
		literals,
		parameters,
		outer_values,
		locals,
		lines,
		default_params,
		instructions,
		functions,
		stack_size,
		generator,
		var_params,
	})
}

struct Writer(Vec<u8>);

impl Writer {
	fn u32(&mut self, v: u32) {
		self.0.extend_from_slice(&v.to_le_bytes());
	}

	fn i64(&mut self, v: i64) {
		self.0.extend_from_slice(&v.to_le_bytes());
	}

	fn u64(&mut self, v: u64) {
		self.0.extend_from_slice(&v.to_le_bytes());
	}

	fn count(&mut self, n: usize) {
		self.i64(n as i64);
	}

	fn constant(&mut self, c: &Constant) {
		self.u32(c.type_tag());
		match c {
			Constant::Null => {}
			Constant::Integer(i) => self.i64(*i),
			Constant::Float(x) => self.0.extend_from_slice(&x.to_le_bytes()),
			Constant::Bool(b) => self.i64(i64::from(*b)),
			Constant::String(bytes) => {
				self.count(bytes.len());
				self.0.extend_from_slice(bytes);
			}
		}
	}
}

fn write_proto(w: &mut Writer, f: &FunctionProto) {
	w.u32(PART);
	w.constant(&f.source_name);
	w.constant(&f.name);
	w.u32(PART);
	w.count(f.literals.len());
	w.count(f.parameters.len());
	w.count(f.outer_values.len());
	w.count(f.locals.len());
	w.count(f.lines.len());
	w.count(f.default_params.len());
	w.count(f.instructions.len());
	w.count(f.functions.len());
	w.u32(PART);
	f.literals.iter().for_each(|c| w.constant(c));
	w.u32(PART);
	f.parameters.iter().for_each(|c| w.constant(c));
	w.u32(PART);
	for o in &f.outer_values {
		w.u64(o.kind);
		w.constant(&o.src);
		w.constant(&o.name);
	}
	w.u32(PART);
	for l in &f.locals {
		w.constant(&l.name);
		w.u64(l.pos);
		w.u64(l.start_op);
		w.u64(l.end_op);
	}
	w.u32(PART);
	for l in &f.lines {
		w.i64(l.line);
		w.i64(l.op);
	}
	w.u32(PART);
	f.default_params.iter().for_each(|&d| w.i64(d));
	w.u32(PART);
	for i in &f.instructions {
		w.0.extend_from_slice(&i.arg1.to_le_bytes());
		w.0.extend_from_slice(&[i.op, i.arg0, i.arg2, i.arg3]);
	}
	w.u32(PART);
	f.functions.iter().for_each(|p| write_proto(w, p));
	w.i64(f.stack_size);
	w.0.push(u8::from(f.generator));
	w.i64(f.var_params);
}
