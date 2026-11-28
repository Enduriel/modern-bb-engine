//! Where a panic in a native function's Rust code stops.
//!
//! The VM calls natives through `extern "C"` functions, and a panic can't unwind through
//! one: it would abort the process. [`catching`] runs a native's Rust code and hands a
//! panic back as its message, for the caller to raise as a Squirrel error in the script
//! that made the call. Every nested native call has its own, so an unwind only ever
//! passes the Rust frames between the panic and the native it happened in, never the VM's.
//!
//! The panic hook still runs first (it prints the message and where it came from). A
//! host whose hook treats a panic as the end of the process asks [`in_native_call`]
//! whether this one is going to be caught.
//!
//! The VM's other calls into Rust (print handlers, compile errors, release hooks, the
//! profiler's hook) catch nothing: a panic there still ends the process. They run their
//! Rust code in [`uncaught`], so a native's open [`catching`] further out doesn't make
//! the hook take such a panic for one that will be caught. A host that runs foreign
//! callbacks while a native is open (an event loop's work, pumped from a native's wait)
//! does the same with [`outside_native_call`].

use std::any::Any;
use std::cell::Cell;
use std::panic::{AssertUnwindSafe, catch_unwind};

thread_local! {
	/// How many [`catching`] calls are open on this thread.
	static DEPTH: Cell<u32> = const { Cell::new(0) };
}

/// Whether this thread is running a native function's Rust code, where a panic is caught
/// and raised as a Squirrel error instead of ending the process. For a panic hook.
pub fn in_native_call() -> bool {
	DEPTH.get() > 0
}

/// Run `f` (a native's Rust code): its result, or the message of the panic that ended it.
///
/// The state `f` was changing when it panicked stays as the unwind left it: borrows are
/// released and guards dropped, but work it was half way through is not undone.
#[inline]
pub(crate) fn catching<R>(f: impl FnOnce() -> R) -> Result<R, String> {
	DEPTH.set(DEPTH.get() + 1);
	let result = catch_unwind(AssertUnwindSafe(f));
	DEPTH.set(DEPTH.get() - 1);
	result.map_err(message)
}

/// Run `f`, where a panic isn't caught by an open native, with [`in_native_call`] false
/// while it runs, whatever natives are open further out. For code a native's call runs
/// that a panic can't unwind out of: foreign callbacks, behind an `extern "C"` boundary
/// that aborts the process on a panic (an event loop's work, pumped while the game waits
/// in a native). A panic hook then sees such a panic as the end of the process it is.
///
/// The open natives count again once `f` returns, or once an unwind out of it has passed
/// (by then the hook has run).
#[inline]
pub fn outside_native_call<R>(f: impl FnOnce() -> R) -> R {
	/// Puts the open natives back, on return or unwind.
	struct Restore(u32);
	impl Drop for Restore {
		fn drop(&mut self) {
			DEPTH.set(self.0);
		}
	}
	let _restore = Restore(DEPTH.replace(0));
	f()
}

/// Run `f` from an `extern "C"` entry point that doesn't catch a panic
/// ([`outside_native_call`]: the VM's own calls into Rust other than natives).
#[inline]
pub(crate) fn uncaught<R>(f: impl FnOnce() -> R) -> R {
	outside_native_call(f)
}

/// A caught panic's message; the payload is dropped here, where a panic in its own drop
/// can't escape either.
#[cold]
fn message(payload: Box<dyn Any + Send>) -> String {
	let text = match payload.downcast_ref::<&str>() {
		Some(text) => (*text).to_string(),
		None => payload.downcast_ref::<String>().cloned().unwrap_or_else(|| "a panic without a message".to_string()),
	};
	if let Err(second) = catch_unwind(AssertUnwindSafe(move || drop(payload))) {
		std::mem::forget(second);
	}
	text
}
