//! What code computes into a register, and what a call's parts are: the questions a
//! transpiler asks before it changes a call ("which instruction makes argument 1 of
//! this `spawnDetail`?").
//!
//! Answers only come from straight-line code. When a jump could reach the point in
//! question from somewhere the scan can't see, there is no single answer and the
//! result is `None`, never a guess.

use std::collections::HashMap;

use super::operands::writes;
use super::{Code, Constant, Instr, InstrId, Op};

/// A call, and the registers it works on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Call {
	/// The `Call` (or `TailCall`) instruction.
	pub call: usize,
	/// The instruction that puts the function in its register (`PrepCallK` for a
	/// method or global by name, `PrepCall`, `GetK`, `Load`, ...), when there is one
	/// ([`Code::last_write`]; the prep, for a call found from its prep).
	pub load: Option<usize>,
	/// The function's name, when `load` looks it up by a string literal and the load
	/// is this call's alone: a `PrepCallK`, or a `GetK` or `Load` into a temporary.
	/// A function in a local (`local f = this.foo; f();`) has no name: the literal
	/// names the local's value, which other code may read too.
	pub name: Option<String>,
	/// The register holding the function.
	pub function: u8,
	/// The register holding `this`, the first of the call's arguments as the VM counts them.
	pub this: u8,
	/// The registers of the arguments after `this`, in order.
	pub args: Vec<u8>,
	/// Where the result goes, or `None` when it is dropped.
	pub result: Option<u8>,
}

impl Code {
	/// For each instruction a jump (or a trap's handler) lands on, where those jumps are.
	fn landings(&self) -> HashMap<usize, Vec<usize>> {
		let index: HashMap<InstrId, usize> = (0..self.len()).filter_map(|i| self.id(i).map(|id| (id, i))).collect();
		let mut out: HashMap<usize, Vec<usize>> = HashMap::new();
		for i in 0..self.len() {
			if let Some(target) = self.get(i).and_then(|instr| instr.jump).and_then(|t| index.get(&t)) {
				out.entry(*target).or_default().push(i);
			}
		}
		out
	}

	/// Whether a closure the function makes captures `register` (an outer value on a
	/// local of this frame).
	fn captured(&self, register: u8) -> bool {
		let functions = &self.shape().functions;
		(0..self.len()).filter_map(|i| self.get(i)).filter(|c| c.op == Op::Closure).any(|c| {
			usize::try_from(c.arg1).ok().and_then(|f| functions.get(f)).is_some_and(|f| {
				// The kind is the low half of what the VM writes (see `verify`).
				f.outer_values.iter().any(|o| o.kind as u32 == 0 && o.src == Constant::Integer(i64::from(register)))
			})
		})
	}

	/// Whether a jump lands on the instruction at `i`.
	pub fn is_jump_target(&self, i: usize) -> bool {
		self.landings().contains_key(&i)
	}

	/// The instruction that last writes `register` before the one at `before` runs.
	/// `None` when nothing before it writes the register (a parameter, or a value
	/// left from earlier), or when a jump from outside the code between them lands
	/// in it, so the value could come from another path, or when a trap's handler
	/// that catches into the register lands in it (the value is the exception).
	///
	/// Writes from other frames are `None` too: when a closure the function makes
	/// captures the register (it writes it through its outer value, from any call or
	/// metamethod), or when a call between them runs its callee in a frame that covers
	/// the register (from the call's `this` on).
	pub fn last_write(&self, register: u8, before: usize) -> Option<usize> {
		let before = before.min(self.len());
		if self.captured(register) {
			return None;
		}
		let writer = (0..before).rev().find(|&j| self.get(j).is_some_and(|instr| writes(instr).contains(&register)))?;
		let clobbered = (writer + 1..before).any(|k| self.get(k).is_some_and(|c| matches!(c.op, Op::Call | Op::TailCall) && register >= c.arg2));
		if clobbered {
			return None;
		}
		let landings = self.landings();
		let catches = |k: usize| self.get(k).is_some_and(|t| t.op == Op::PushTrap && t.arg0 == register);
		let straight = (writer + 1..=before).all(|j| {
			landings.get(&j).is_none_or(|from| from.iter().all(|&k| writer < k && k < before && !catches(k)))
		});
		straight.then_some(writer)
	}

	/// The call at `i`: `i` is the `Call`/`TailCall`, or the `PrepCall`/`PrepCallK` that
	/// sets one up (then the first call after it on the registers it prepared, unless
	/// something writes them again first; its `load` is `i`).
	pub fn call(&self, i: usize) -> Option<Call> {
		let instr = self.get(i)?;
		let (call, load) = match instr.op {
			Op::Call | Op::TailCall => (i, None),
			Op::PrepCall | Op::PrepCallK => {
				let (function, this) = (instr.arg0, instr.arg3);
				let calls = |c: &Instr| matches!(c.op, Op::Call | Op::TailCall) && c.arg1 as u8 == function && c.arg2 == this;
				let rewrites = |c: &Instr| writes(c).iter().any(|&r| r == function || r == this);
				let next = (i + 1..self.len()).find(|&j| self.get(j).is_some_and(|c| calls(c) || rewrites(c)))?;
				if !self.get(next).is_some_and(calls) {
					return None;
				}
				(next, Some(i))
			}
			_ => return None,
		};
		let c = self.get(call)?;
		let (function, this, count) = (c.arg1 as u8, c.arg2, c.arg3);
		let load = load.or_else(|| self.last_write(function, call));
		let name = load.and_then(|l| {
			let loader = self.get(l)?;
			match loader.op {
				Op::PrepCallK if loader.arg0 == function => {
					self.literals.get(loader.arg1 as usize)?.as_text().map(|t| t.into_owned())
				}
				Op::GetK | Op::Load if loader.arg0 == function && self.local_at(function, call).is_none() => {
					self.literals.get(loader.arg1 as usize)?.as_text().map(|t| t.into_owned())
				}
				_ => None,
			}
		});
		Some(Call {
			call,
			load,
			name,
			function,
			this,
			args: (1..count).map(|k| this.wrapping_add(k)).collect(),
			result: (c.arg0 != 0xFF).then_some(c.arg0),
		})
	}
}
