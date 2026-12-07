//! The save stream's string and bool parameters (`writeString`, `writeBool`), which take
//! any value as the original's take it, with a warning when it isn't a string or a bool, and
//! its number parameters, which take a string as 0 (verified in the original).
//!
//! Every other native checks its arguments' types, but vanilla's own `tag_collection`
//! (every entity's and the world's `Flags`) saves any flag value that isn't an integer,
//! float or bool with `writeString`, so a flag set to `null` or a table must still save.
//! The original's Sqrat bindings convert (disassembled 2026-10-20): a string parameter
//! (`Var<std::string>`, `0x4a33e0`) is the value's `sq_tostring` text up to its first zero
//! byte (null is `"(null : 0x00000000)"`, verified in the original; an array
//! `"(array : 0x…)"`, an instance with `_tostring` what that returns); a bool parameter
//! (`Var<bool>`, `0x586df0`) is `sq_tobool`: null, 0, 0.0 and false are false, every other
//! value true.

use squirrel::{DynNumber, FromArg, SQVM, SqObjectType, SqStrongRef, SqText};

use crate::html_log::{self, Class};

/// Any argument as the original's string parameters read it, and its type.
pub(crate) struct AnyText {
	pub bytes: Vec<u8>,
	pub kind: SqObjectType,
}

impl FromArg for AnyText {
	const MASK: &'static str = ".";

	fn from_arg(vm: &SQVM, value: SqStrongRef) -> Result<Self, String> {
		let kind = value.kind();
		let mut bytes = match kind {
			// The original's `sq_tostring` gives null an object's shape, where our VM's
			// gives "null".
			SqObjectType::Null => b"(null : 0x00000000)".to_vec(),
			_ => value.get_value::<SqText>(vm).and_then(|t| t.0).unwrap_or_default(),
		};
		if let Some(end) = bytes.iter().position(|&b| b == 0) {
			bytes.truncate(end);
		}
		Ok(AnyText { bytes, kind })
	}
}

/// Any argument as the original's bool parameters read it, and its type.
pub(crate) struct AnyBool {
	pub value: bool,
	pub kind: SqObjectType,
}

impl FromArg for AnyBool {
	const MASK: &'static str = ".";

	fn from_arg(vm: &SQVM, value: SqStrongRef) -> Result<Self, String> {
		let kind = value.kind();
		let truth = match kind {
			SqObjectType::Null => false,
			SqObjectType::Integer => value.get_value::<i64>(vm).is_some_and(|n| n != 0),
			SqObjectType::Float => value.get_value::<f64>(vm).is_some_and(|f| f != 0.0),
			SqObjectType::Bool => value.get_value::<bool>(vm).unwrap_or(false),
			_ => true,
		};
		Ok(AnyBool { value: truth, kind })
	}
}

/// A number argument as the original's number parameters read it: a string is 0.
pub(crate) struct AnyNumber {
	pub value: DynNumber,
	pub kind: SqObjectType,
}

impl FromArg for AnyNumber {
	const MASK: &'static str = ".";

	fn from_arg(vm: &SQVM, value: SqStrongRef) -> Result<Self, String> {
		let kind = value.kind();
		let value = match kind {
			SqObjectType::Integer => DynNumber::Int(value.get_value::<i64>(vm).unwrap_or(0)),
			SqObjectType::Float => DynNumber::Float(value.get_value::<f64>(vm).unwrap_or(0.0)),
			SqObjectType::String => DynNumber::Int(0),
			_ => return Err(format!("invalid type {} ; expected: 'integer|float'", type_name(kind))),
		};
		Ok(AnyNumber { value, kind })
	}
}

/// Log that `native` was given a `kind` where it takes `expected`, and what it wrote.
pub(crate) fn warn(native: &str, kind: SqObjectType, expected: &str, wrote: &str) {
	let text = format!(
		"{native} was given {} where it takes {expected}, and writes {wrote}, as the original does",
		type_name(kind)
	);
	html_log::engine(Class::Warning, "Save", &text);
}

/// `kind` as Squirrel's `typeof` names it, with its article.
fn type_name(kind: SqObjectType) -> &'static str {
	match kind {
		SqObjectType::Null => "null",
		SqObjectType::Integer => "an integer",
		SqObjectType::Float => "a float",
		SqObjectType::Bool => "a bool",
		SqObjectType::String => "a string",
		SqObjectType::Table => "a table",
		SqObjectType::Array => "an array",
		SqObjectType::Closure | SqObjectType::NativeClosure => "a function",
		SqObjectType::Class => "a class",
		SqObjectType::Instance => "an instance",
		SqObjectType::Generator => "a generator",
		SqObjectType::UserData => "a userdata",
		SqObjectType::WeakRef => "a weakref",
		SqObjectType::Thread => "a thread",
		_ => "another value",
	}
}
