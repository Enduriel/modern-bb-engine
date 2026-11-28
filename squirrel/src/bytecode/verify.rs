//! Checking code before the VM runs it.
//!
//! The VM trusts its bytecode: a register past the frame, a literal past the table or
//! a jump out of the function is memory corruption, not a script error. The compiler
//! never makes such code; a transpiler can. [`verify`] accepts only code whose every
//! instruction stays inside its function's tables and frame, read from the VM's
//! interpreter loop (`SQVM::Execute`, see [`operands`](super::operands)):
//!
//! - registers below the stack size (0xFF where an operand allows "none"), literals,
//!   outer values and nested functions inside their tables;
//! - the comparison, bitwise and kind selectors among the values the VM handles;
//!   no `LoadFloat` or float `AppendArray` (they read 8 bytes from a 4-byte operand in
//!   this 64-bit VM);
//! - a new table or array's reserved size between 0 and [`MAX_NEW_OBJECT_SIZE`];
//! - a call's arguments (its first register plus their count) inside the frame,
//!   with at least `this`; `LoadNulls`', `Foreach`'s and `Yield`'s register runs too;
//! - jumps to an instruction of the function, and no path that runs past the last
//!   instruction;
//! - exception traps balanced: every path reaches each instruction with the same
//!   number of traps pushed, never pops more than it pushed, and returns or makes a
//!   tail call with none (the compiler pops them before a `return`);
//! - `Yield` only in a generator (the compiler makes every function that yields one);
//! - the stack holding the parameters; the nested functions' outer values and default
//!   parameters (read from this frame when a closure is made) inside it; at least
//!   one parameter (`this`);
//! - for a whole stream ([`verify_tree`]), no outer values in the root, whose closure
//!   the VM makes with every outer null;
//! - debug information the VM reads unchecked: locals' registers inside the stack, and
//!   the names of locals and outer values strings.
//!
//! Code that fails is rejected, never repaired.

use std::fmt;

use super::code::MAX_STACK_SIZE;
use super::operands::{
	AAT_BOOL, AAT_INT, AAT_LITERAL, AAT_STACK, Arg, BITWISE_OPS, CMP_OPS, NEW_SLOT_ATTRIBUTES_FLAG, NEW_SLOT_STATIC_FLAG, args,
};
use super::{Code, Constant, FunctionProto, Instr, Op};

/// The most slots a `NewObj` may reserve: far over any literal the compiler makes,
/// and a bounded allocation.
pub const MAX_NEW_OBJECT_SIZE: i64 = 1 << 20;

/// Why code was rejected.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VerifyError {
	/// The instruction at fault, if one is.
	pub instruction: Option<usize>,
	pub message: String,
}

impl fmt::Display for VerifyError {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		match self.instruction {
			Some(i) => write!(f, "instruction {i}: {}", self.message),
			None => f.write_str(&self.message),
		}
	}
}

impl std::error::Error for VerifyError {}

fn fail<T>(instruction: Option<usize>, message: impl Into<String>) -> Result<T, VerifyError> {
	Err(VerifyError { instruction, message: message.into() })
}

/// Check `proto`'s own code (not its nested functions', which a transpiler can't
/// change) and how its nested functions read its frame.
pub fn verify(proto: &FunctionProto) -> Result<(), VerifyError> {
	let code = Code::decode(proto).map_err(|e| VerifyError { instruction: None, message: e.0 })?;
	let ss = proto.stack_size;
	if !(1..=MAX_STACK_SIZE).contains(&ss) {
		return fail(None, format!("stack size {ss} outside 1 to {MAX_STACK_SIZE}"));
	}
	if (proto.parameters.len() as i64) > ss {
		return fail(None, format!("stack size {ss} can't hold the {} parameters", proto.parameters.len()));
	}
	// Every function takes `this`. With `...` the VM puts the arguments' array in the
	// register after the named parameters: with none at all, the one below the frame.
	if proto.parameters.is_empty() {
		return fail(None, "a function with no parameters (it has at least `this`)");
	}
	if proto.literals.len() > i32::MAX as usize {
		return fail(None, "too many literals");
	}
	for i in 0..code.len() {
		check_instruction(&code, proto, i)?;
	}
	check_flow(&code)?;
	// Debug information: the VM reads a local's register and hands the names out as C
	// strings unchecked, when it reports an error or a script asks for `getstackinfos`.
	for local in &proto.locals {
		if local.pos >= ss as u64 {
			return fail(None, format!("local {} is register {}, outside the stack's {ss}", local.name, local.pos));
		}
		if !matches!(local.name, Constant::String(_)) {
			return fail(None, format!("a local's name ({}) isn't a string", local.name));
		}
	}
	for outer in &proto.outer_values {
		if !matches!(outer.name, Constant::String(_)) {
			return fail(None, format!("an outer value's name ({}) isn't a string", outer.name));
		}
	}
	for (n, child) in proto.functions.iter().enumerate() {
		for outer in &child.outer_values {
			if !matches!(outer.name, Constant::String(_)) {
				return fail(None, format!("nested function {n}: an outer value's name ({}) isn't a string", outer.name));
			}
			let Constant::Integer(src) = outer.src else {
				return fail(None, format!("nested function {n}: an outer value's source isn't an integer"));
			};
			// The kind is a 4-byte enum the VM writes as 8 bytes: the high half is whatever
			// was there, and the VM reads only the low half.
			let limit = match outer.kind as u32 {
				0 => ss,
				1 => proto.outer_values.len() as i64,
				k => return fail(None, format!("nested function {n}: outer value kind {k}")),
			};
			if !(0..limit).contains(&src) {
				return fail(None, format!("nested function {n}: outer value {} reads {src}, outside {limit}", outer.name));
			}
		}
		for &d in &child.default_params {
			if !(0..ss).contains(&d) {
				return fail(None, format!("nested function {n}: a default parameter at register {d}, outside the stack's {ss}"));
			}
		}
	}
	Ok(())
}

/// [`verify`] `root` and every function nested in it, to any depth: what a whole stream
/// must pass before the VM may run it. An error in a nested function names it.
///
/// The root has no function around it: the VM makes its closure with every outer value
/// null, so a root with any is rejected (and with none, no nested function can copy
/// one from it).
pub fn verify_tree(root: &FunctionProto) -> Result<(), VerifyError> {
	if !root.outer_values.is_empty() {
		return fail(None, format!("the root function has {} outer values (it has no function to take them from)", root.outer_values.len()));
	}
	verify_nested(root)
}

/// [`verify`] `proto` and every function nested in it.
fn verify_nested(proto: &FunctionProto) -> Result<(), VerifyError> {
	verify(proto)?;
	for (n, child) in proto.functions.iter().enumerate() {
		verify_nested(child).map_err(|e| {
			let name = child.name_text().unwrap_or_else(|| format!("#{n}"));
			VerifyError { instruction: e.instruction, message: format!("in nested function {name}: {}", e.message) }
		})?;
	}
	Ok(())
}

fn check_instruction(code: &Code, proto: &FunctionProto, i: usize) -> Result<(), VerifyError> {
	let instr = code.get(i).expect("in range");
	let ss = proto.stack_size;
	let at = Some(i);
	let name = instr.op.name();
	let raw = [i64::from(instr.arg0), i64::from(instr.arg1), i64::from(instr.arg2), i64::from(instr.arg3)];
	let reg = |v: i64| (0..ss).contains(&v);
	for (w, arg) in args(instr).into_iter().enumerate() {
		let v = raw[w];
		let ok = match arg {
			Arg::Unused | Arg::Immediate | Arg::Flags | Arg::Jump => true,
			Arg::Reg => reg(v),
			Arg::RegOrNone => v == 0xFF || reg(v),
			Arg::Literal => (0..proto.literals.len() as i64).contains(&v),
			Arg::Outer => (0..proto.outer_values.len() as i64).contains(&v),
			Arg::Function => (0..proto.functions.len() as i64).contains(&v),
			Arg::Count => v >= 0,
			Arg::CmpOp => CMP_OPS.iter().any(|(o, _)| i64::from(*o) == v),
			Arg::BitwiseOp => BITWISE_OPS.iter().any(|(o, _)| i64::from(*o) == v),
			Arg::NewObjKind => (0..=2).contains(&v),
			Arg::AppendKind => [AAT_STACK, AAT_LITERAL, AAT_INT, AAT_BOOL].iter().any(|&k| i64::from(k) == v),
			Arg::RegPair => v >= 0 && reg(v >> 16) && reg(v & 0xFFFF),
			Arg::BaseClass => v == -1 || reg(v),
			Arg::Invalid => false,
		};
		if !ok {
			let what = match arg {
				Arg::Reg | Arg::RegOrNone | Arg::RegPair | Arg::BaseClass => format!("a register outside the stack's {ss}"),
				Arg::Literal => format!("a literal outside the table's {}", proto.literals.len()),
				Arg::Outer => format!("an outer value outside the {}", proto.outer_values.len()),
				Arg::Function => format!("a nested function outside the {}", proto.functions.len()),
				Arg::Invalid if instr.op == Op::LoadFloat => "LoadFloat can't hold a float in this VM (use Load of a literal)".to_string(),
				Arg::Invalid => "a float AppendArray can't hold a float in this VM (append a literal)".to_string(),
				_ => "a value the VM doesn't handle".to_string(),
			};
			return fail(at, format!("{name}'s arg{w} = {v}: {what}"));
		}
	}
	let within = |first: i64, count: i64, what: &str| -> Result<(), VerifyError> {
		if first < 0 || count < 0 || first + count > ss {
			return fail(at, format!("{name}: {what} (registers {first} to {}) run past the stack's {ss}", first + count - 1));
		}
		Ok(())
	};
	match instr.op {
		Op::Call | Op::TailCall => {
			if raw[3] < 1 {
				return fail(at, format!("{name} with no arguments (it needs at least `this`)"));
			}
			within(raw[2], raw[3], "its arguments")?;
		}
		Op::LoadNulls => within(raw[0], raw[1], "the registers it clears")?,
		// The size a new table or array reserves room for.
		Op::NewObj if instr.arg3 != super::operands::NOT_CLASS && !(0..=MAX_NEW_OBJECT_SIZE).contains(&raw[1]) => {
			return fail(at, format!("NewObj reserving {} slots (0 to {MAX_NEW_OBJECT_SIZE})", raw[1]));
		}
		Op::Foreach => within(raw[2], 3, "its key, value and iterator")?,
		Op::Yield => {
			if !proto.generator {
				return fail(at, "Yield in a function that isn't a generator");
			}
			within(0, raw[2], "the registers it keeps")?
		}
		Op::NewSlotA => {
			if raw[0] & !i64::from(NEW_SLOT_ATTRIBUTES_FLAG | NEW_SLOT_STATIC_FLAG) != 0 {
				return fail(at, format!("NewSlotA flags {:#x}", raw[0]));
			}
			if raw[0] & i64::from(NEW_SLOT_ATTRIBUTES_FLAG) != 0 && raw[2] < 1 {
				return fail(at, "NewSlotA with attributes reads the register before arg2, and arg2 is 0");
			}
		}
		_ => {}
	}
	Ok(())
}

/// The instructions control can go to after `i` (not counting exceptions, which go to
/// the trap handlers [`Op::PushTrap`] names), and how each changes the trap count.
fn successors(code: &Code, i: usize, instr: &Instr) -> Vec<(usize, i64)> {
	let target = code.jump_target(i);
	let next = i + 1;
	match instr.op {
		Op::Return | Op::Throw => vec![],
		Op::Jmp => target.map(|t| (t, 0)).into_iter().collect(),
		// The handler runs with the trap gone; the code after it with the trap pushed.
		Op::PushTrap => [Some((next, 1)), target.map(|t| (t, 0))].into_iter().flatten().collect(),
		Op::PopTrap => vec![(next, -i64::from(instr.arg0))],
		// `_FINISH(0)` (a generator resumed), `_FINISH(1)` (skip the PostForeach), the exit.
		Op::Foreach => [Some((next, 0)), Some((next + 1, 0)), target.map(|t| (t, 0))].into_iter().flatten().collect(),
		_ => [Some((next, 0)), target.map(|t| (t, 0))].into_iter().flatten().collect(),
	}
}

/// No path runs past the end, and traps balance (see the module docs).
fn check_flow(code: &Code) -> Result<(), VerifyError> {
	let len = code.len();
	if len == 0 {
		return fail(None, "a function with no instructions");
	}
	let mut depth: Vec<Option<i64>> = vec![None; len];
	depth[0] = Some(0);
	let mut work = vec![0usize];
	while let Some(i) = work.pop() {
		let d = depth[i].expect("queued with a depth");
		let instr = code.get(i).expect("in range");
		if instr.op == Op::Return && d != 0 {
			return fail(Some(i), format!("returns with {d} exception trap(s) still pushed (PopTrap them first)"));
		}
		// A tail call hands the frame to the callee, traps and all: the callee's error
		// would run this function's handler against the callee's tables.
		if instr.op == Op::TailCall && d != 0 {
			return fail(Some(i), format!("a tail call with {d} exception trap(s) still pushed (PopTrap them first, or make it a Call)"));
		}
		for (next, change) in successors(code, i, instr) {
			if next >= len {
				return fail(Some(i), "runs past the function's last instruction");
			}
			let nd = d + change;
			if nd < 0 {
				return fail(Some(i), format!("pops {} trap(s) with {d} pushed", -change));
			}
			match depth[next] {
				None => {
					depth[next] = Some(nd);
					work.push(next);
				}
				Some(seen) if seen != nd => {
					return fail(Some(next), format!("reached with {seen} and with {nd} exception traps pushed"));
				}
				Some(_) => {}
			}
		}
	}
	Ok(())
}
