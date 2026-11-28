//! The values a closure stream holds: what `WriteObject` can serialize.

use std::fmt;

use squirrel_sys::{
	tagSQObjectType_OT_BOOL as OT_BOOL, tagSQObjectType_OT_FLOAT as OT_FLOAT, tagSQObjectType_OT_INTEGER as OT_INTEGER,
	tagSQObjectType_OT_NULL as OT_NULL, tagSQObjectType_OT_STRING as OT_STRING,
};

/// A literal, a name or a parameter in a function's code. Strings are bytes, as
/// Squirrel's are (the game's are cp1252, mods' usually UTF-8).
#[derive(Clone, Debug)]
pub enum Constant {
	Null,
	Integer(i64),
	Float(f64),
	Bool(bool),
	String(Vec<u8>),
}

impl Constant {
	/// A string constant from text.
	pub fn string(text: &str) -> Self {
		Constant::String(text.as_bytes().to_vec())
	}

	/// The text of a string constant (lossy for bytes that aren't UTF-8), or `None`.
	pub fn as_text(&self) -> Option<std::borrow::Cow<'_, str>> {
		match self {
			Constant::String(bytes) => Some(String::from_utf8_lossy(bytes)),
			_ => None,
		}
	}

	/// The stream's type tag for this value (`SQObjectType`).
	pub(crate) fn type_tag(&self) -> u32 {
		(match self {
			Constant::Null => OT_NULL,
			Constant::Integer(_) => OT_INTEGER,
			Constant::Float(_) => OT_FLOAT,
			Constant::Bool(_) => OT_BOOL,
			Constant::String(_) => OT_STRING,
		}) as u32
	}

	/// The tags [`type_tag`](Self::type_tag) gives, back to which kind they are.
	pub(crate) fn kind_of_tag(tag: u32) -> Option<ConstantKind> {
		match tag {
			t if t == OT_NULL as u32 => Some(ConstantKind::Null),
			t if t == OT_INTEGER as u32 => Some(ConstantKind::Integer),
			t if t == OT_FLOAT as u32 => Some(ConstantKind::Float),
			t if t == OT_BOOL as u32 => Some(ConstantKind::Bool),
			t if t == OT_STRING as u32 => Some(ConstantKind::String),
			_ => None,
		}
	}
}

/// Which kind of [`Constant`] a stream tag stands for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ConstantKind {
	Null,
	Integer,
	Float,
	Bool,
	String,
}

/// Equal when the same kind and value; floats compare by bits, so a `NaN` literal
/// equals itself and `0.0` differs from `-0.0` (as the compiler's constant pool
/// tells them apart).
impl PartialEq for Constant {
	fn eq(&self, other: &Self) -> bool {
		match (self, other) {
			(Constant::Null, Constant::Null) => true,
			(Constant::Integer(a), Constant::Integer(b)) => a == b,
			(Constant::Float(a), Constant::Float(b)) => a.to_bits() == b.to_bits(),
			(Constant::Bool(a), Constant::Bool(b)) => a == b,
			(Constant::String(a), Constant::String(b)) => a == b,
			_ => false,
		}
	}
}

/// As Squirrel source would write it: `null`, `1`, `0.25`, `true`, `"text"`.
impl fmt::Display for Constant {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		match self {
			Constant::Null => f.write_str("null"),
			Constant::Integer(i) => write!(f, "{i}"),
			Constant::Float(x) if x.is_finite() && x.fract() == 0.0 => write!(f, "{x:.1}"),
			Constant::Float(x) => write!(f, "{x}"),
			Constant::Bool(b) => write!(f, "{b}"),
			Constant::String(bytes) => write!(f, "{:?}", String::from_utf8_lossy(bytes)),
		}
	}
}

/// A constant as a Squirrel value: pushed as one, read from one (`None` for a value no
/// stream can hold: a table, a closure, …).
impl crate::types::SqValue for Constant {
	type Item<'a> = Constant;

	fn push_value(self, vm: &crate::SQVM) {
		match self {
			Constant::Null => vm.push_null(),
			Constant::Integer(i) => vm.push_integer(i),
			Constant::Float(x) => vm.push_float(x),
			Constant::Bool(b) => vm.push_bool(b),
			Constant::String(bytes) => vm.push_bytes(&bytes),
		}
	}

	fn read<'a>(vm: &'a crate::SQVM, idx: i64) -> Option<Constant> {
		use crate::SqObjectType;
		Some(match vm.get_type(idx) {
			SqObjectType::Null => Constant::Null,
			SqObjectType::Integer => Constant::Integer(vm.get_integer(idx).ok()?),
			SqObjectType::Float => Constant::Float(vm.get_float(idx).ok()?),
			SqObjectType::Bool => Constant::Bool(vm.get_bool(idx).ok()?),
			SqObjectType::String => Constant::String(vm.get_bytes_ref(idx)?.to_vec()),
			_ => return None,
		})
	}
}

impl crate::function::IntoSqReturn for Constant {
	fn push_return(self, vm: &crate::SQVM) -> Result<i64, String> {
		crate::types::SqValue::push_value(self, vm);
		Ok(1)
	}
}

/// A native's argument that must be a constant: `null`, an integer, a float, a bool or
/// a string.
impl crate::function::SqArg for Constant {
	type Item<'a> = Constant;

	fn push_typemask(mask: &mut String) {
		mask.push_str("o|i|f|b|s");
	}

	fn from_sq<'a>(vm: &'a crate::SQVM, idx: i64) -> Result<Constant, String> {
		<Constant as crate::types::SqValue>::read(vm, idx).ok_or_else(|| "expected null, an integer, a float, a bool or a string".to_string())
	}
}

impl crate::SqStrongRef {
	/// A constant as a held Squirrel value.
	pub fn constant(vm: &crate::SQVM, value: Constant) -> Self {
		crate::types::SqValue::push_value(value, vm);
		let held = Self::from_stack(vm, -1);
		unsafe { squirrel_sys::sq_pop(vm.as_ptr(), 1) };
		held
	}
}
