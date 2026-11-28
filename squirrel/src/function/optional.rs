//! [`Optional`]: a trailing parameter a script may leave out.
//!
//! `Option<T>` is a parameter a script must give, which may be `null`. `Optional<T>`
//! is one it may leave out: then the native gets `None`. Only the last parameters may be
//! optional (a required one after an optional one is refused when the native is made).
//! The VM checks the count (at least the required ones, at most all of them) and the
//! types of the ones given. A parameter that may be both left out and `null` is
//! `Optional<Option<T>>` ([`Optional::flatten`] turns it into one `Option`).

use super::SqArg;
use crate::SQVM;

/// A trailing parameter that may be left out (see [the module docs](self)).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Optional<T>(pub Option<T>);

impl<T> Optional<Option<T>> {
	/// Left out or `null`, as one `Option`.
	pub fn flatten(self) -> Option<T> {
		self.0.flatten()
	}
}

impl<T: SqArg> SqArg for Optional<T> {
	type Item<'a> = Optional<T::Item<'a>>;
	const OPTIONAL: bool = true;

	fn push_typemask(mask: &mut String) {
		T::push_typemask(mask);
	}

	fn from_sq<'a>(vm: &'a SQVM, idx: i64) -> Result<Optional<T::Item<'a>>, String> {
		// The arguments run up to the closure's free variable, at the top.
		if idx >= vm.stack_top() {
			return Ok(Optional(None));
		}
		T::from_sq(vm, idx).map(|v| Optional(Some(v)))
	}
}
