//! Typed reads and writes against the Squirrel value stack: the low-level
//! marshalling primitives every higher layer (argument extraction, return
//! pushing, the trampoline) builds on.
//!
//! These are deliberately `pub(crate)`: the raw stack is an implementation detail
//! the `squirrel` crate owns and abstracts over (typed `register`/`make_closure`
//! signatures, `ClassBuilder` properties/methods). Downstream crates must never
//! touch the stack directly — extend the typed abstractions here instead. (If you
//! are tempted to make one of these `pub`, that is the signal to add an
//! abstraction, not to widen the surface.)

use std::ffi::{CString, c_char};

use super::SQVM;
use crate::{SQ_OK, SqObjectType};

/// A number on the stack, as [`SQVM::stack_number`] reads it.
enum StackNumber {
	Integer(i64),
	Float(f64),
}

impl SQVM {
	/// Number of values currently on the stack. During a native call this
	/// includes `this` (index 1), the call arguments, and any bound free
	/// variables (which sit above the arguments).
	pub(crate) fn stack_top(&self) -> i64 {
		unsafe { squirrel_sys::sq_gettop(self.as_ptr()) }
	}

	/// Make room for `n` more values above the top. A native's frame is only sure of a few
	/// (`MIN_STACK_OVERHEAD`, 15), and a push past the stack's end isn't checked, so code
	/// that pushes more (e.g. one value a level of nesting) reserves first. Fails only
	/// inside a metamethod call, where the VM won't move its stack.
	pub(crate) fn reserve_stack(&self, n: i64) -> Result<(), String> {
		if unsafe { squirrel_sys::sq_reservestack(self.as_ptr(), n) } == SQ_OK {
			Ok(())
		} else {
			unsafe { squirrel_sys::sq_reseterror(self.as_ptr()) };
			Err("the VM can't make room on its stack here (inside a metamethod)".to_string())
		}
	}

	pub(crate) fn get_type(&self, idx: i64) -> SqObjectType {
		// Never panic: this runs inside the `extern "C"` trampoline (via `Number`,
		// `This`, `SqRef`, …) where unwinding across the C frame is UB. A valid
		// stack index always yields a known `OT_*` tag, but an unrecognized tag
		// (corruption, or an out-of-range index) degrades to `Null`, which every
		// caller treats as "not the type I wanted" and rejects gracefully.
		SqObjectType::try_from(unsafe { squirrel_sys::sq_gettype(self.as_ptr(), idx) })
			.unwrap_or(SqObjectType::Null)
	}

	pub(crate) fn get_integer(&self, idx: i64) -> Result<i64, String> {
		let mut value: i64 = 0;
		let res = unsafe { squirrel_sys::sq_getinteger(self.as_ptr(), idx, &mut value) };
		if res != SQ_OK {
			return Err(format!("expected an integer at parameter {}", idx - 1));
		}
		Ok(value)
	}

	pub(crate) fn get_float(&self, idx: i64) -> Result<f64, String> {
		let mut value: f64 = 0.0;
		let res = unsafe { squirrel_sys::sq_getfloat(self.as_ptr(), idx, &mut value) };
		if res != SQ_OK {
			return Err(format!("expected a float at parameter {}", idx - 1));
		}
		Ok(value)
	}

	/// A native's integer argument: only an integer. (The original's Sqrat bindings took
	/// any value; see `docs/differences.md`.)
	pub(crate) fn strict_int(&self, idx: i64) -> Result<i64, String> {
		match self.stack_number(idx) {
			Some(StackNumber::Integer(n)) => Ok(n),
			_ => Err(self.wrong_type(idx, "integer")),
		}
	}

	/// A native's float argument: a float, or an integer widened (which loses nothing).
	pub(crate) fn strict_number(&self, idx: i64) -> Result<f64, String> {
		match self.stack_number(idx) {
			Some(StackNumber::Float(f)) => Ok(f),
			Some(StackNumber::Integer(n)) => Ok(n as f64),
			None => Err(self.wrong_type(idx, "integer|float")),
		}
	}

	/// The error for a value of the wrong type at `idx`, in the words of the VM's own
	/// parameter check.
	pub(crate) fn wrong_type(&self, idx: i64, expected: &str) -> String {
		if idx > 0 {
			let got = format!("{:?}", self.get_type(idx)).to_lowercase();
			format!("parameter {} has an invalid type '{got}' ; expected: '{expected}'", idx - 1)
		} else {
			self.wrong_value(idx, expected)
		}
	}

	/// The error for a value (not a parameter, e.g. one written to a property) of the wrong
	/// type at `idx`.
	pub(crate) fn wrong_value(&self, idx: i64, expected: &str) -> String {
		let got = format!("{:?}", self.get_type(idx)).to_lowercase();
		format!("the value has an invalid type '{got}' ; expected: '{expected}'")
	}

	/// The integer or float at `idx`, read from the stack once (a native's numeric
	/// arguments are its most common ones), or `None` for any other value.
	fn stack_number(&self, idx: i64) -> Option<StackNumber> {
		let mut raw = std::mem::MaybeUninit::<squirrel_sys::HSQOBJECT>::uninit();
		// SAFETY: on success `sq_getstackobj` initializes `raw`, and the union field read
		// is the one its type tag names.
		if unsafe { squirrel_sys::sq_getstackobj(self.as_ptr(), idx, raw.as_mut_ptr()) } < 0 {
			return None;
		}
		let raw = unsafe { raw.assume_init() };
		match SqObjectType::try_from(raw._type) {
			Ok(SqObjectType::Integer) => Some(StackNumber::Integer(unsafe { raw._unVal.nInteger })),
			Ok(SqObjectType::Float) => Some(StackNumber::Float(unsafe { raw._unVal.fFloat })),
			_ => None,
		}
	}

	pub(crate) fn get_bool(&self, idx: i64) -> Result<bool, String> {
		let mut value: squirrel_sys::SQBool = 0;
		let res = unsafe { squirrel_sys::sq_getbool(self.as_ptr(), idx, &mut value) };
		if res != SQ_OK {
			return Err(format!("expected a bool at parameter {}", idx - 1));
		}
		Ok(value != 0)
	}

	/// Borrow the string at `idx` directly from the stack — no copy.
	///
	/// The returned slice points into the (immutable, non-relocated) Squirrel
	/// string object, which stays alive on the stack for the whole native call,
	/// so the borrow is valid for as long as the `&self` borrow of the VM.
	pub(crate) fn get_str_ref(&self, idx: i64) -> Result<&str, String> {
		let bytes = self
			.get_bytes_ref(idx)
			.ok_or_else(|| format!("expected a string at parameter {}", idx - 1))?;
		std::str::from_utf8(bytes).map_err(|_| format!("parameter {} is not valid UTF-8", idx - 1))
	}

	/// The raw bytes of the string at `idx` (no UTF-8 check), borrowed like
	/// [`get_str_ref`](Self::get_str_ref); `None` if it is not a string.
	pub(crate) fn get_bytes_ref(&self, idx: i64) -> Option<&[u8]> {
		// `sq_getstringandsize` fetches pointer and length together, so they are
		// guaranteed to describe the same string object (one FFI crossing).
		let mut c_str_ptr: *const c_char = std::ptr::null();
		let mut size: squirrel_sys::SQInteger = 0;
		let res = unsafe {
			squirrel_sys::sq_getstringandsize(self.as_ptr(), idx, &mut c_str_ptr, &mut size)
		};
		// Defensive: a valid string never has a negative length, but guard the
		// cast to `usize` so a malformed size can't produce an oversized slice.
		if res != SQ_OK || size < 0 || c_str_ptr.is_null() {
			return None;
		}
		Some(unsafe { std::slice::from_raw_parts(c_str_ptr as *const u8, size as usize) })
	}

	pub(crate) fn get_string(&self, idx: i64) -> Result<String, String> {
		self.get_str_ref(idx).map(str::to_owned)
	}

	pub(crate) fn push_null(&self) {
		unsafe { squirrel_sys::sq_pushnull(self.as_ptr()) };
	}

	pub(crate) fn push_integer(&self, value: i64) {
		unsafe { squirrel_sys::sq_pushinteger(self.as_ptr(), value) };
	}

	pub(crate) fn push_float(&self, value: f64) {
		unsafe { squirrel_sys::sq_pushfloat(self.as_ptr(), value) };
	}

	pub(crate) fn push_bool(&self, value: bool) {
		unsafe { squirrel_sys::sq_pushbool(self.as_ptr(), value as squirrel_sys::SQBool) };
	}

	pub(crate) fn push_string(&self, value: &str) {
		self.push_bytes(value.as_bytes());
	}

	/// Push a string of raw bytes (Squirrel strings needn't be UTF-8).
	pub(crate) fn push_bytes(&self, value: &[u8]) {
		unsafe {
			squirrel_sys::sq_pushstring(
				self.as_ptr(),
				value.as_ptr() as *const c_char,
				value.len() as i64,
			)
		};
	}

	pub(crate) fn push_str(&mut self, s: &str) {
		unsafe {
			squirrel_sys::sq_pushstring(self.as_ptr(), s.as_ptr() as *const c_char, s.len() as i64);
		}
	}

	/// Raise a Squirrel exception with `message` and return the sentinel that a
	/// native closure must hand back so the VM unwinds the call.
	pub(crate) fn throw_error(&self, message: &str) -> squirrel_sys::SQInteger {
		// `sq_throwerror` copies the string, so a temporary `CString` is fine.
		// Fall back to a static message if the error text itself has a NUL byte.
		let c_message = std::ffi::CString::new(message)
			.unwrap_or_else(|_| CString::new("native function error").unwrap());
		unsafe { squirrel_sys::sq_throwerror(self.as_ptr(), c_message.as_ptr()) }
	}
}
