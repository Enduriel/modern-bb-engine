//! A function's instructions as an editable list (Harmony's `CodeInstruction` list).
//!
//! The VM's jumps are offsets relative to the jumping instruction, so inserting or
//! removing anything would break them. Here a jump names the instruction it goes to
//! (an [`InstrId`], Harmony's `Label`) and the offset is worked out on [`Code::encode`].
//! The debug information is held the same way: each line-table entry and each
//! local's live range is anchored to an instruction, so it moves with it.
//!
//! - Inserting before an instruction moves its line-table entries onto the first
//!   inserted one: the new code reports the line of the code it was put in front of.
//!   Jumps to that instruction still go to it, past the new code; [`Code::retarget`]
//!   moves them.
//! - Inserting after an instruction leaves everything where it was: the new code
//!   reports that instruction's line.
//! - Removing an instruction hands its line entries, local ranges and the jumps to it
//!   on to the instruction after it.
//!
//! The parameters, outer values, default parameters, nested functions and the
//! generator and varargs flags are fixed: a transpiler changes the code, not the
//! function's shape.

use std::collections::HashMap;
use std::fmt;

use super::{Constant, FunctionProto, LineInfo, LocalVarInfo, Op, RawInstruction};

/// An instruction's identity in a [`Code`], kept through inserts and removals.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct InstrId(u32);

/// One instruction. For an opcode that jumps ([`Op::jump_base`]) `jump` names its
/// target and `arg1` is ignored (worked out on encode); otherwise `jump` is `None`.
#[derive(Clone, Debug, PartialEq)]
pub struct Instr {
	pub op: Op,
	pub arg0: u8,
	pub arg1: i32,
	pub arg2: u8,
	pub arg3: u8,
	pub jump: Option<InstrId>,
}

impl Instr {
	pub fn new(op: Op, arg0: u8, arg1: i32, arg2: u8, arg3: u8) -> Self {
		Instr { op, arg0, arg1, arg2, arg3, jump: None }
	}
}

/// Where a piece of debug information sits: at an instruction, or past the last.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Anchor {
	At(InstrId),
	End,
}

#[derive(Clone, Debug, PartialEq)]
struct Local {
	name: Constant,
	pos: u64,
	start: Anchor,
	end: Anchor,
}

/// Why code can't be decoded or encoded.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CodeError(pub String);

impl fmt::Display for CodeError {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		f.write_str(&self.0)
	}
}

impl std::error::Error for CodeError {}

/// A function's code, editable (see the module docs).
#[derive(Clone, Debug)]
pub struct Code {
	instrs: Vec<(InstrId, Instr)>,
	lines: Vec<(i64, Anchor)>,
	locals: Vec<Local>,
	next_id: u32,
	/// The literal table; [`add_literal`](Self::add_literal) appends.
	pub literals: Vec<Constant>,
	/// The registers the function uses; [`alloc_temp`](Self::alloc_temp) grows it.
	pub stack_size: i64,
	/// The function as decoded, for what stays fixed.
	shape: FunctionProto,
}

/// Registers are byte operands, and 0xFF means "none" in several of them.
pub const MAX_STACK_SIZE: i64 = 0xFF;

impl Code {
	/// Decode `proto`'s instructions. Fails on an opcode the VM doesn't have, or a
	/// jump or debug entry outside the function.
	pub fn decode(proto: &FunctionProto) -> Result<Code, CodeError> {
		let len = proto.instructions.len();
		let id = |i: usize| InstrId(i as u32);
		let anchor = |op: u64, what: &str| -> Result<Anchor, CodeError> {
			match usize::try_from(op) {
				Ok(i) if i < len => Ok(Anchor::At(id(i))),
				Ok(i) if i == len => Ok(Anchor::End),
				_ => Err(CodeError(format!("{what} at instruction {op}, past the function's {len}"))),
			}
		};
		let mut instrs = Vec::with_capacity(len);
		for (i, raw) in proto.instructions.iter().enumerate() {
			let op = Op::from_u8(raw.op).ok_or_else(|| CodeError(format!("instruction {i}: no opcode {:#x}", raw.op)))?;
			let mut instr = Instr::new(op, raw.arg0, raw.arg1, raw.arg2, raw.arg3);
			if let Some(base) = op.jump_base() {
				let target = i as i64 + base + i64::from(raw.arg1);
				if !(0..len as i64).contains(&target) {
					return Err(CodeError(format!("instruction {i} ({}) jumps to {target}, outside the function's {len}", op.name())));
				}
				instr.jump = Some(id(target as usize));
				instr.arg1 = 0;
			}
			instrs.push((id(i), instr));
		}
		let lines = proto
			.lines
			.iter()
			.map(|l| Ok((l.line, anchor(l.op as u64, "a line entry")?)))
			.collect::<Result<_, CodeError>>()?;
		let locals = proto
			.locals
			.iter()
			.map(|l| {
				Ok(Local {
					name: l.name.clone(),
					pos: l.pos,
					start: anchor(l.start_op, "a local's start")?,
					end: anchor(l.end_op, "a local's end")?,
				})
			})
			.collect::<Result<_, CodeError>>()?;
		let mut shape = proto.clone();
		shape.instructions.clear();
		shape.lines.clear();
		shape.locals.clear();
		shape.literals.clear();
		Ok(Code {
			instrs,
			lines,
			locals,
			next_id: len as u32,
			literals: proto.literals.clone(),
			stack_size: proto.stack_size,
			shape,
		})
	}

	/// The function with this code: the inverse of [`decode`](Self::decode). Fails on
	/// a jump without a target (or a target that is gone), or a target on an opcode
	/// that doesn't jump.
	pub fn encode(&self) -> Result<FunctionProto, CodeError> {
		let len = self.instrs.len();
		let index: HashMap<InstrId, usize> = self.instrs.iter().enumerate().map(|(i, (id, _))| (*id, i)).collect();
		let at = |a: Anchor| match a {
			Anchor::At(id) => index[&id],
			Anchor::End => len,
		};
		let mut instructions = Vec::with_capacity(len);
		for (i, (_, instr)) in self.instrs.iter().enumerate() {
			let arg1 = match (instr.op.jump_base(), instr.jump) {
				(Some(base), Some(target)) => {
					let t = *index.get(&target).ok_or_else(|| CodeError(format!("instruction {i} ({}) jumps to an instruction that was removed", instr.op.name())))?;
					i32::try_from(t as i64 - i as i64 - base).map_err(|_| CodeError(format!("instruction {i}: jump too far")))?
				}
				(Some(_), None) => return Err(CodeError(format!("instruction {i} ({}) jumps but has no target", instr.op.name()))),
				(None, Some(_)) => return Err(CodeError(format!("instruction {i} ({}) doesn't jump but has a target", instr.op.name()))),
				(None, None) => instr.arg1,
			};
			instructions.push(RawInstruction { op: instr.op as u8, arg0: instr.arg0, arg1, arg2: instr.arg2, arg3: instr.arg3 });
		}
		let mut proto = self.shape.clone();
		proto.instructions = instructions;
		proto.lines = self.lines.iter().map(|&(line, a)| LineInfo { line, op: at(a) as i64 }).collect();
		proto.locals = self
			.locals
			.iter()
			.map(|l| LocalVarInfo { name: l.name.clone(), pos: l.pos, start_op: at(l.start) as u64, end_op: at(l.end) as u64 })
			.collect();
		proto.literals = self.literals.clone();
		proto.stack_size = self.stack_size;
		Ok(proto)
	}

	/// The function's fixed parts: name, parameters, outer values, nested functions.
	pub fn shape(&self) -> &FunctionProto {
		&self.shape
	}

	pub fn len(&self) -> usize {
		self.instrs.len()
	}

	pub fn is_empty(&self) -> bool {
		self.instrs.is_empty()
	}

	pub fn get(&self, i: usize) -> Option<&Instr> {
		self.instrs.get(i).map(|(_, instr)| instr)
	}

	pub fn get_mut(&mut self, i: usize) -> Option<&mut Instr> {
		self.instrs.get_mut(i).map(|(_, instr)| instr)
	}

	/// The identity of the instruction at `i`, for a jump to it.
	pub fn id(&self, i: usize) -> Option<InstrId> {
		self.instrs.get(i).map(|(id, _)| *id)
	}

	/// Where the instruction `id` is now, or `None` once removed.
	pub fn index_of(&self, id: InstrId) -> Option<usize> {
		self.instrs.iter().position(|(i, _)| *i == id)
	}

	/// Where the instruction at `i` jumps to, if it jumps.
	pub fn jump_target(&self, i: usize) -> Option<usize> {
		self.get(i)?.jump.and_then(|t| self.index_of(t))
	}

	/// The source line the VM reports for the instruction at `i` (its error lines): that
	/// of the last line entry at or before it.
	pub fn line_of(&self, i: usize) -> i64 {
		let index: HashMap<InstrId, usize> = self.instrs.iter().enumerate().map(|(i, (id, _))| (*id, i)).collect();
		let mut line = self.lines.first().map_or(0, |l| l.0);
		for &(l, a) in &self.lines {
			let at = match a {
				Anchor::At(id) => index[&id],
				Anchor::End => self.instrs.len(),
			};
			if at <= i {
				line = l;
			}
		}
		line
	}

	fn fresh(&mut self, instrs: Vec<Instr>) -> Vec<(InstrId, Instr)> {
		instrs
			.into_iter()
			.map(|instr| {
				let id = InstrId(self.next_id);
				self.next_id += 1;
				(id, instr)
			})
			.collect()
	}

	/// Insert `instrs` in front of the instruction at `i` (`i == len()` appends). The
	/// line entries at `i` move onto the first of them; jumps to `i` still go to it.
	pub fn insert_before(&mut self, i: usize, instrs: Vec<Instr>) -> Result<Vec<InstrId>, CodeError> {
		if i > self.len() {
			return Err(CodeError(format!("no instruction {i} to insert before (the function has {})", self.len())));
		}
		let new = self.fresh(instrs);
		let ids: Vec<InstrId> = new.iter().map(|(id, _)| *id).collect();
		if let Some(&first) = ids.first() {
			let from = self.id(i).map_or(Anchor::End, Anchor::At);
			for line in &mut self.lines {
				if line.1 == from {
					line.1 = Anchor::At(first);
				}
			}
		}
		self.instrs.splice(i..i, new);
		Ok(ids)
	}

	/// Insert `instrs` after the instruction at `i`; they report its line.
	pub fn insert_after(&mut self, i: usize, instrs: Vec<Instr>) -> Result<Vec<InstrId>, CodeError> {
		if i >= self.len() {
			return Err(CodeError(format!("no instruction {i} to insert after (the function has {})", self.len())));
		}
		let new = self.fresh(instrs);
		let ids = new.iter().map(|(id, _)| *id).collect();
		self.instrs.splice(i + 1..i + 1, new);
		Ok(ids)
	}

	/// Remove the instruction at `i`. What pointed at it (jumps, line entries, local
	/// ranges) points at the one after it; a jump to the last instruction can't move,
	/// so removing that one is an error.
	pub fn remove(&mut self, i: usize) -> Result<Instr, CodeError> {
		let Some(id) = self.id(i) else {
			return Err(CodeError(format!("no instruction {i} to remove (the function has {})", self.len())));
		};
		let next = self.id(i + 1);
		if next.is_none() && self.instrs.iter().any(|(_, instr)| instr.jump == Some(id)) {
			return Err(CodeError(format!("instruction {i} is the last and a jump goes to it")));
		}
		self.retarget_id(id, next);
		Ok(self.instrs.remove(i).1)
	}

	/// Send the jumps that go to the instruction at `from` to the one at `to` instead,
	/// with its line entries and local ranges (for code inserted before `from` that the
	/// jumps should run).
	pub fn retarget(&mut self, from: usize, to: usize) -> Result<(), CodeError> {
		let (Some(from_id), Some(to_id)) = (self.id(from), self.id(to)) else {
			return Err(CodeError(format!("retarget({from}, {to}): the function has {} instructions", self.len())));
		};
		self.retarget_id(from_id, Some(to_id));
		Ok(())
	}

	fn retarget_id(&mut self, from: InstrId, to: Option<InstrId>) {
		let to_anchor = to.map_or(Anchor::End, Anchor::At);
		for (_, instr) in &mut self.instrs {
			if instr.jump == Some(from) {
				instr.jump = to;
			}
		}
		for line in &mut self.lines {
			if line.1 == Anchor::At(from) {
				line.1 = to_anchor;
			}
		}
		for local in &mut self.locals {
			for a in [&mut local.start, &mut local.end] {
				if *a == Anchor::At(from) {
					*a = to_anchor;
				}
			}
		}
	}

	/// A register no local or temporary of the function uses: one past its stack.
	pub fn alloc_temp(&mut self) -> Result<u8, CodeError> {
		if self.stack_size >= MAX_STACK_SIZE {
			return Err(CodeError(format!("no register left: the function already uses {}", self.stack_size)));
		}
		self.stack_size += 1;
		Ok((self.stack_size - 1) as u8)
	}

	/// The index of `value` in the literal table, added if it isn't there.
	pub fn add_literal(&mut self, value: Constant) -> i32 {
		match self.literals.iter().position(|l| *l == value) {
			Some(i) => i as i32,
			None => {
				self.literals.push(value);
				(self.literals.len() - 1) as i32
			}
		}
	}

	/// The name of the parameter or local alive in `register` at instruction `i`, or
	/// `None` when the register only holds temporaries there.
	pub fn local_at(&self, register: u8, i: usize) -> Option<String> {
		let index: HashMap<InstrId, usize> = self.instrs.iter().enumerate().map(|(i, (id, _))| (*id, i)).collect();
		let at = |a: Anchor| match a {
			Anchor::At(id) => index[&id],
			Anchor::End => self.instrs.len(),
		};
		self.locals
			.iter()
			.rev()
			.find(|l| l.pos == u64::from(register) && at(l.start) <= i && i <= at(l.end))
			.map(|l| &l.name)
			.or_else(|| self.shape.parameters.get(usize::from(register)))
			.map(|n| n.as_text().map_or_else(|| n.to_string(), |t| t.into_owned()))
	}

	/// The register of the parameter or local `name` alive at instruction `i`.
	pub fn register_of(&self, name: &str, i: usize) -> Option<u8> {
		let index: HashMap<InstrId, usize> = self.instrs.iter().enumerate().map(|(i, (id, _))| (*id, i)).collect();
		let at = |a: Anchor| match a {
			Anchor::At(id) => index[&id],
			Anchor::End => self.instrs.len(),
		};
		// The innermost (last declared) local of that name whose range holds `i`.
		self.locals
			.iter()
			.rev()
			.find(|l| l.name.as_text().is_some_and(|n| n == name) && at(l.start) <= i && i <= at(l.end))
			.map(|l| l.pos as u8)
			.or_else(|| {
				self.shape.parameters.iter().position(|p| p.as_text().is_some_and(|n| n == name)).map(|p| p as u8)
			})
	}
}
