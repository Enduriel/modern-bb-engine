//! [`Native<T>`]: read a native-class instance argument back into its payload.

use super::payload::{class_name_of, describe, payload_ptr};
use crate::SQVM;
use crate::function::SqArg;

/// A native-class instance argument, yielding a clone of its Rust payload `T`.
///
/// Use it as a parameter type so a native function can accept one of its own
/// instances and recover the typed value — e.g. `getVecDistance(a: Native<Vec2f>,
/// b: Native<Vec2f>)`. The Squirrel type mask is `x` (any instance); the concrete
/// `T` is then checked by typetag + `TypeId`, erroring if it does not match (the error
/// names both classes, e.g. `parameter 1 has an invalid type 'vec2f' ; expected: 'vec2i'`).
pub struct Native<T>(pub T);

impl<T: Clone + 'static> SqArg for Native<T> {
	type Item<'a> = Native<T>;

	fn push_typemask(mask: &mut String) {
		mask.push('x');
	}

	fn from_sq<'a>(vm: &'a SQVM, idx: i64) -> Result<Native<T>, String> {
		match unsafe { payload_ptr::<T>(vm, idx) } {
			Some(payload) => Ok(Native(unsafe { (*payload).value.clone() })),
			None => Err(format!(
				"parameter {} has an invalid type '{}' ; expected: '{}'",
				idx - 1,
				describe(vm, idx),
				class_name_of::<T>()
			)),
		}
	}
}
