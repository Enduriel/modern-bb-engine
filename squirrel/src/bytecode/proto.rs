//! One function's code, field for field as `SQFunctionProto::Save` writes it.

use super::Constant;

/// One VM instruction as stored: 8 bytes, `_arg1` (a 32-bit operand) then `op` and
/// the three byte operands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RawInstruction {
	pub op: u8,
	pub arg0: u8,
	pub arg1: i32,
	pub arg2: u8,
	pub arg3: u8,
}

/// A value the function reads from outside it: a local of an enclosing function
/// (`kind` 0, `src` its stack position) or an outer of the enclosing function
/// (`kind` 1, `src` its index). Only `kind`'s low 32 bits mean anything: the VM
/// writes a 4-byte enum into the 8 bytes.
#[derive(Clone, Debug, PartialEq)]
pub struct OuterValue {
	pub kind: u64,
	pub src: Constant,
	pub name: Constant,
}

/// Debug information for a local: its name, its stack position and the
/// instructions it is alive over (`start_op` to `end_op`).
#[derive(Clone, Debug, PartialEq)]
pub struct LocalVarInfo {
	pub name: Constant,
	pub pos: u64,
	pub start_op: u64,
	pub end_op: u64,
}

/// Debug information: `op` starts code from source line `line`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LineInfo {
	pub line: i64,
	pub op: i64,
}

/// A function's code: its instructions with the tables they index into, its debug
/// information and the functions nested in it (indexed by `_OP_CLOSURE`).
#[derive(Clone, Debug, PartialEq)]
pub struct FunctionProto {
	/// The script it was compiled from (`"scripts/…/x.nut"`).
	pub source_name: Constant,
	/// Its name from its declaration, or [`Constant::Null`] when anonymous; the
	/// script's top-level body is `"main"`.
	pub name: Constant,
	pub literals: Vec<Constant>,
	/// The parameters' names, `this` first.
	pub parameters: Vec<Constant>,
	pub outer_values: Vec<OuterValue>,
	pub locals: Vec<LocalVarInfo>,
	pub lines: Vec<LineInfo>,
	/// The stack positions of the default values of the last parameters.
	pub default_params: Vec<i64>,
	pub instructions: Vec<RawInstruction>,
	pub functions: Vec<FunctionProto>,
	/// The registers the function uses (its stack frame's size).
	pub stack_size: i64,
	pub generator: bool,
	/// Whether it takes `...` (1) or not (0).
	pub var_params: i64,
}

impl FunctionProto {
	/// The source line the function starts on: its first line-table entry, as the
	/// VM reports it (`SQFunctionProto::FirstLine`), or 0 without line information.
	pub fn first_line(&self) -> i64 {
		self.lines.first().map_or(0, |l| l.line)
	}

	/// Its name as text, or `None` for an anonymous function.
	pub fn name_text(&self) -> Option<String> {
		self.name.as_text().map(|t| t.into_owned())
	}
}
