//! What each operand of each instruction means, read from the VM's interpreter loop
//! (`SQVM::Execute` in `sqvm.cpp`). The verifier checks operands by it and the
//! disassembler prints them by it.

use super::{Instr, Op};

/// What one operand of an instruction is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Arg {
	/// Not read by the VM.
	Unused,
	/// A register (stack slot of the frame).
	Reg,
	/// A register, or 0xFF for none.
	RegOrNone,
	/// An index into the literal table.
	Literal,
	/// An index into the function's outer values.
	Outer,
	/// An index into the nested functions.
	Function,
	/// A jump (its target is the instruction's [`Instr::jump`]).
	Jump,
	/// A number the VM uses as is.
	Immediate,
	/// How many registers from the instruction's first register on (`LoadNulls`'
	/// count, a call's argument count, `Yield`'s registers kept).
	Count,
	/// A comparison: one of [`CMP_OPS`].
	CmpOp,
	/// A bitwise operation: one of [`BITWISE_OPS`].
	BitwiseOp,
	/// `NewObj`'s kind: table (0), array (1) or class (2).
	NewObjKind,
	/// `AppendArray`'s source kind: register (0), literal (1), integer (2), bool (4).
	AppendKind,
	/// `CompArith`'s pair: the object's register in the high 16 bits, the value's
	/// in the low.
	RegPair,
	/// A class's base register as a 32-bit operand, or -1 for none.
	BaseClass,
	/// Flag bits the VM tests (`NewSlotA`'s attributes and static flags; `Eq`'s
	/// literal flag; `Return`'s and `Yield`'s 0xFF for "no value").
	Flags,
	/// Operands no correct code has: `LoadFloat` (reads 8 bytes from a 4-byte field
	/// in this 64-bit VM) and `AppendArray`'s float kind.
	Invalid,
}

/// The comparisons `Cmp` and `JCmp` take (`CmpOP`): `>`, `>=`, `<`, `<=`, `<=>`.
pub const CMP_OPS: [(u8, &str); 5] = [(0, ">"), (2, ">="), (3, "<"), (4, "<="), (5, "<=>")];
/// The operations `BitW` takes (`BitWiseOP`).
pub const BITWISE_OPS: [(u8, &str); 6] = [(0, "&"), (2, "|"), (3, "^"), (4, "<<"), (5, ">>"), (6, ">>>")];

/// `AppendArray`'s kinds (`AppendArrayType`).
pub const AAT_STACK: u8 = 0;
pub const AAT_LITERAL: u8 = 1;
pub const AAT_INT: u8 = 2;
pub const AAT_FLOAT: u8 = 3;
pub const AAT_BOOL: u8 = 4;
/// `NewObj`'s kinds (`NewObjectType`).
pub const NOT_TABLE: u8 = 0;
pub const NOT_ARRAY: u8 = 1;
pub const NOT_CLASS: u8 = 2;
/// `NewSlotA`'s flags.
pub const NEW_SLOT_ATTRIBUTES_FLAG: u8 = 0x01;
pub const NEW_SLOT_STATIC_FLAG: u8 = 0x02;

/// What `arg0`, `arg1`, `arg2` and `arg3` of `instr` are. Some depend on another
/// operand (`Eq`'s literal flag, `NewObj`'s and `AppendArray`'s kind, `Return`'s and
/// `Yield`'s "no value").
pub fn args(instr: &Instr) -> [Arg; 4] {
	use Arg::*;
	match instr.op {
		Op::Line => [Unused, Immediate, Unused, Unused],
		Op::Load => [Reg, Literal, Unused, Unused],
		Op::LoadInt => [Reg, Immediate, Unused, Unused],
		Op::LoadFloat => [Reg, Invalid, Unused, Unused],
		Op::DLoad => [Reg, Literal, Reg, Literal],
		// A tail call of something not a script closure falls through to `Call`.
		Op::TailCall | Op::Call => [RegOrNone, Reg, Reg, Count],
		Op::PrepCall => [Reg, Reg, Reg, Reg],
		Op::PrepCallK => [Reg, Literal, Reg, Reg],
		Op::GetK => [Reg, Literal, Reg, Unused],
		Op::Move => [Reg, Reg, Unused, Unused],
		Op::NewSlot | Op::Set => [RegOrNone, Reg, Reg, Reg],
		Op::Delete | Op::Get | Op::Exists | Op::InstanceOf => [Reg, Reg, Reg, Unused],
		Op::Eq | Op::Ne => [Reg, if instr.arg3 != 0 { Literal } else { Reg }, Reg, Flags],
		Op::Add | Op::Sub | Op::Mul | Op::Div | Op::Mod => [Reg, Reg, Reg, Unused],
		Op::BitW => [Reg, Reg, Reg, BitwiseOp],
		Op::Return => [Flags, if instr.arg0 != 0xFF { Reg } else { Unused }, Unused, Unused],
		Op::LoadNulls => [Reg, Count, Unused, Unused],
		Op::LoadRoot | Op::GetBase | Op::Throw => [Reg, Unused, Unused, Unused],
		Op::LoadBool => [Reg, Immediate, Unused, Unused],
		Op::DMove => [Reg, Reg, Reg, Reg],
		Op::Jmp => [Unused, Jump, Unused, Unused],
		Op::JCmp => [Reg, Jump, Reg, CmpOp],
		Op::Jz => [Reg, Jump, Unused, Unused],
		Op::SetOuter => [RegOrNone, Outer, Reg, Unused],
		Op::GetOuter => [Reg, Outer, Unused, Unused],
		Op::NewObj => match instr.arg3 {
			NOT_CLASS => [Reg, BaseClass, RegOrNone, NewObjKind],
			_ => [Reg, Immediate, Unused, NewObjKind],
		},
		Op::AppendArray => [
			Reg,
			match instr.arg2 {
				AAT_STACK => Reg,
				AAT_LITERAL => Literal,
				AAT_INT | AAT_BOOL => Immediate,
				_ => Invalid,
			},
			AppendKind,
			Unused,
		],
		Op::CompArith => [Reg, RegPair, Reg, Immediate],
		Op::Inc | Op::PInc => [Reg, Reg, Reg, Immediate],
		Op::IncL => [Unused, Reg, Unused, Immediate],
		Op::PIncL => [Reg, Reg, Unused, Immediate],
		Op::Cmp => [Reg, Reg, Reg, CmpOp],
		Op::And | Op::Or => [Reg, Jump, Reg, Unused],
		Op::Neg | Op::Not | Op::BwNot | Op::Clone | Op::TypeOf | Op::Resume => [Reg, Reg, Unused, Unused],
		Op::Closure => [Reg, Function, RegOrNone, Unused],
		// `Yield` keeps the value in arg1 unless it is 0xFF; then returns like `Return`.
		Op::Yield => [Flags, if instr.arg0 != 0xFF { Reg } else { RegOrNone }, Count, Unused],
		Op::Foreach => [Reg, Jump, Reg, Unused],
		Op::PostForeach => [Reg, Jump, Unused, Unused],
		Op::PushTrap => [Reg, Jump, Unused, Unused],
		Op::PopTrap => [Count, Unused, Unused, Unused],
		Op::NewSlotA => [Flags, Reg, Reg, Reg],
		Op::Close => [Unused, Reg, Unused, Unused],
	}
}
