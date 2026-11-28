//! [`FromArg`]: a native parameter type defined outside this crate.
//!
//! The parameter types this crate knows ([`SqArg`]) read their argument straight off the
//! VM's stack, which stays inside the crate. A crate built on it makes its own parameter
//! type by naming the Squirrel types it takes (the type mask, checked by the VM before the
//! native runs) and turning the argument, retained, into the value the native gets, or an
//! error that becomes the script's.

use super::{SqArg, SqStrongRef};
use crate::SQVM;

/// A native parameter type defined outside this crate (see [the module docs](self)):
///
/// ```ignore
/// struct Entity(SqStrongRef);
/// impl FromArg for Entity {
///     const MASK: &'static str = "t|x";
///     fn from_arg(vm: &SQVM, value: SqStrongRef) -> Result<Self, String> { … }
/// }
/// vm.register("travel", |e: Entity| { … });
/// ```
pub trait FromArg: Sized + 'static {
	/// The type-mask letters for the argument (`sq_setparamscheck`'s: `i`, `n`, `s`, `t`,
	/// `a`, `x`, `c`, `o`, `.`, … joined by `|`).
	const MASK: &'static str;

	/// The parameter's value from the argument (one the mask let through), or the error
	/// the script gets (prefixed with `parameter N: `).
	fn from_arg(vm: &SQVM, value: SqStrongRef) -> Result<Self, String>;
}

impl<T: FromArg> SqArg for T {
	type Item<'a> = T;
	fn push_typemask(mask: &mut String) {
		mask.push_str(T::MASK);
	}
	fn from_sq<'a>(vm: &'a SQVM, idx: i64) -> Result<T, String> {
		T::from_arg(vm, SqStrongRef::from_stack(vm, idx)).map_err(|error| format!("parameter {}: {error}", idx - 1))
	}
}
