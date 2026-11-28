//! The roster id argument of `World.getRoster`/`createRoster`/`deleteRoster`.
//!
//! The original's bindings read it as an integer without checking: a value that isn't
//! a number reads as whatever the stack slot held, the VM's address (disassembled,
//! `0x4f8a00`), so every such id names the same roster (`createRoster("foo")` and
//! `getRoster("bar")` are one roster). We raise an error instead, so a mod relying on
//! it learns its id is wrong (an intentional divergence).

use squirrel::{FromArg, SQVM, SqObjectType, SqRef, SqStrongRef};

/// A roster id parameter: an integer, or a float read as one (truncated, as Sqrat's
/// integer read does). Anything else is an error that says how to make an id from a name
/// (so the mask is `.`: the check is this type's, with that message). The roster it
/// names is `RosterKey::of_id`'s: the id's 32 bits.
pub(crate) struct RosterId(pub i64);

impl FromArg for RosterId {
	const MASK: &'static str = ".";
	fn from_arg(vm: &SQVM, value: SqStrongRef) -> Result<Self, String> {
		match value.get_value::<SqRef>(vm) {
			Some(SqRef::Integer(n)) => Ok(RosterId(n)),
			Some(SqRef::Float(f)) => Ok(RosterId(f as i64)),
			other => Err(format!(
				"the roster id must be an integer (got {}); a mod can make one from a name with ::toHash(\"MyModRoster\")",
				type_name(other.as_ref())
			)),
		}
	}
}

/// The value's type as Squirrel's `typeof` names it.
fn type_name(value: Option<&SqRef>) -> &'static str {
	match value {
		None | Some(SqRef::Null) => "null",
		Some(SqRef::Integer(_)) => "integer",
		Some(SqRef::Float(_)) => "float",
		Some(SqRef::Bool(_)) => "bool",
		Some(SqRef::String(_) | SqRef::Bytes(_)) => "string",
		Some(SqRef::Array(_)) => "array",
		Some(SqRef::Table(_)) => "table",
		Some(SqRef::Other(t)) => match t {
			SqObjectType::Closure | SqObjectType::NativeClosure => "function",
			SqObjectType::Class => "class",
			SqObjectType::Instance => "instance",
			SqObjectType::Generator => "generator",
			SqObjectType::UserData => "userdata",
			SqObjectType::WeakRef => "weakref",
			SqObjectType::Thread => "thread",
			_ => "another value",
		},
		Some(_) => "another value",
	}
}
