//! The VM's opcodes (`sqopcodes.h`), by name. Scripts see them as
//! `ModernEngine.Transpiler.Op.<Name>`; the set is part of the modding API and versioned in
//! `docs/modding.md`, since a newer VM can change it.

macro_rules! opcodes {
	($($name:ident = $value:literal,)*) => {
		/// An instruction's opcode.
		#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
		#[repr(u8)]
		pub enum Op {
			$($name = $value,)*
		}

		impl Op {
			/// Every opcode, in value order.
			pub const ALL: &[Op] = &[$(Op::$name,)*];

			/// The opcode with this value, if there is one.
			pub fn from_u8(value: u8) -> Option<Op> {
				match value {
					$($value => Some(Op::$name),)*
					_ => None,
				}
			}

			/// Its name, as scripts see it (`"PrepCallK"`).
			pub fn name(self) -> &'static str {
				match self {
					$(Op::$name => stringify!($name),)*
				}
			}

			/// The opcode with this name.
			pub fn from_name(name: &str) -> Option<Op> {
				match name {
					$(stringify!($name) => Some(Op::$name),)*
					_ => None,
				}
			}
		}
	};
}

opcodes! {
	Line = 0x00,
	Load = 0x01,
	LoadInt = 0x02,
	LoadFloat = 0x03,
	DLoad = 0x04,
	TailCall = 0x05,
	Call = 0x06,
	PrepCall = 0x07,
	PrepCallK = 0x08,
	GetK = 0x09,
	Move = 0x0A,
	NewSlot = 0x0B,
	Delete = 0x0C,
	Set = 0x0D,
	Get = 0x0E,
	Eq = 0x0F,
	Ne = 0x10,
	Add = 0x11,
	Sub = 0x12,
	Mul = 0x13,
	Div = 0x14,
	Mod = 0x15,
	BitW = 0x16,
	Return = 0x17,
	LoadNulls = 0x18,
	LoadRoot = 0x19,
	LoadBool = 0x1A,
	DMove = 0x1B,
	Jmp = 0x1C,
	JCmp = 0x1D,
	Jz = 0x1E,
	SetOuter = 0x1F,
	GetOuter = 0x20,
	NewObj = 0x21,
	AppendArray = 0x22,
	CompArith = 0x23,
	Inc = 0x24,
	IncL = 0x25,
	PInc = 0x26,
	PIncL = 0x27,
	Cmp = 0x28,
	Exists = 0x29,
	InstanceOf = 0x2A,
	And = 0x2B,
	Or = 0x2C,
	Neg = 0x2D,
	Not = 0x2E,
	BwNot = 0x2F,
	Closure = 0x30,
	Yield = 0x31,
	Resume = 0x32,
	Foreach = 0x33,
	PostForeach = 0x34,
	Clone = 0x35,
	TypeOf = 0x36,
	PushTrap = 0x37,
	PopTrap = 0x38,
	Throw = 0x39,
	NewSlotA = 0x3A,
	GetBase = 0x3B,
	Close = 0x3C,
}

impl Op {
	/// For an instruction that jumps, how its `arg1` offset counts: the target is
	/// `index + base + arg1`. `PostForeach` adds one less than the others (the VM's
	/// `ip += arg1 - 1`); `PushTrap`'s target is its handler.
	pub fn jump_base(self) -> Option<i64> {
		match self {
			Op::Jmp | Op::JCmp | Op::Jz | Op::And | Op::Or | Op::Foreach | Op::PushTrap => Some(1),
			Op::PostForeach => Some(0),
			_ => None,
		}
	}
}
