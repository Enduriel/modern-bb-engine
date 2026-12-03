//! The BB `Math` table.
//!
//! Distinct from Squirrel's stdlib math (which the VM already registers at the
//! root as `::sin`/`::sqrt`/… returning floats). BB's `Math.ceil`/`floor` return
//! **floats** (callers tointeger() them at array-index sites) but `Math.round` returns
//! an **integer**; `Math.min`/`max` and `Math.abs` are integer-only (with `minf`/`maxf`/
//! `absf` for floats). Checked against the original (parity probes `menu/math`). The
//! RNG (`rand`/`seedRandom`/`seedRandomString`) shares one [`Prng`] state, created
//! once by the native installer and shared with `color.varyRGB`.

use squirrel::{
	DynNumber, FromArg, Native, Number, SQVM, SqObjectType, SqStrongRef, SqTable, Truncating,
};

use super::overload::{make_dispatcher, overload_key};
use super::prng::Prng;
use super::save::lenient::type_name;
use super::vec::Vec2f;
use crate::html_log::{self, Class};

/// `Math.round`: in f32, add (or below zero subtract) 0.5 and truncate toward zero.
fn round_f32(x: f64) -> i64 {
	let x = x as f32;
	let shifted = if x >= 0.0 { x + 0.5 } else { x - 0.5 };
	cvtt_i32(shifted)
}

/// `Math.getAngleTo`: see the registration.
fn angle_to(a: &Vec2f, b: &Vec2f) -> f64 {
	let (dx, dy) = ((b.x as f32) - (a.x as f32), (b.y as f32) - (a.y as f32));
	// The original's atan2 runs in double and rounds the result to f32. `libm`, not the
	// system's maths library, so every OS gets the same bits.
	let mut angle = (libm::atan2(dx as f64, dy as f64) as f32) * 57.29578_f32;
	if angle < 0.0 {
		angle += 360.0;
	}
	f64::from(-angle)
}

/// A NaN made from operands that aren't NaN is x86's default NaN, negative, as the
/// original's CPU makes it (`pow(-8, 0.333)` is `-nan(ind)` there, probed); ARM64 makes a
/// positive one. The VM's own arithmetic does the same (squirrel-sys `sq_x86nan`).
fn x86_nan(result: f64, operands: &[f64]) -> f64 {
	if result.is_nan() && !operands.iter().any(|x| x.is_nan()) { -f64::NAN } else { result }
}

/// x86 `cvttss2si`: truncate toward zero; NaN or out of `i32` range is `i32::MIN`.
fn cvtt_i32(x: f32) -> i64 {
	if x.is_nan() || x >= 2_147_483_648.0 || x < -2_147_483_648.0 {
		i64::from(i32::MIN)
	} else {
		i64::from(x as i32)
	}
}

/// A `Math.min`/`max` argument: a number truncated, or any other value, which the original
/// reads too (see [`min_max_args`]).
struct AnyInt {
	value: Option<i64>,
	kind: SqObjectType,
}

impl FromArg for AnyInt {
	const MASK: &'static str = ".";

	fn from_arg(vm: &SQVM, value: SqStrongRef) -> Result<Self, String> {
		let kind = value.kind();
		let number = match kind {
			SqObjectType::Integer => value.get_value::<i64>(vm),
			SqObjectType::Float => value.get_value::<f64>(vm).map(|f| f as i64),
			_ => None,
		};
		Ok(AnyInt {
			value: number,
			kind,
		})
	}
}

/// What `Math.min`/`max` compare. The original leaves a non-number's `Var<int>` unset: the
/// second argument reads a stale address, a large positive number, and the first the
/// second's value (probed: `min(9, null)` and `min(null, 9)` are 9, `max(9, null)` large).
/// Legends' `getRosterTierCombat` passes `null` for an origin without a combat cap.
fn min_max_args(native: &str, a: AnyInt, b: AnyInt) -> (i64, i64) {
	let read = |arg: &AnyInt, unset: i64| {
		arg.value.unwrap_or_else(|| {
			let text = format!(
				"{native} was given {} where it takes a number, read as the original does",
				type_name(arg.kind)
			);
			html_log::engine(Class::Warning, "Math", &text);
			unset
		})
	};
	let b = read(&b, i64::from(i32::MAX));
	(read(&a, b), b)
}

/// Register the `Math` table into the root, using the shared [`Prng`] for `rand`.
pub(crate) fn install(vm: &mut SQVM, prng: Prng) {
	// Build every closure first: `make_closure` borrows the VM mutably, so it must
	// finish before the `SqTable` handles (which hold a shared borrow) are made.

	// `Math.rand` is a Sqrat overload: `rand()` (0 args) and `rand(min, max)` (2 args).
	// Register the two leaves under their exact `__sqrat_ol_ rand_N` keys plus a strict
	// dispatcher under `rand`, so a mod can wrap one arity and the dispatcher honours it.
	let rand_0 = {
		let p = prng.clone();
		vm.make_closure(move || -> i64 { p.rand_default() })
	};
	let rand_2 = {
		let p = prng.clone();
		// Vanilla passes floats (its maths on stats), taken truncated.
		vm.make_closure(move |min: Truncating, max: Truncating| -> i64 { p.rand_range(min.0, max.0) })
	};
	let rand_dispatch = make_dispatcher(vm, "rand");

	let entries: Vec<(&str, SqStrongRef)> = vec![
		("seedRandom", {
			let p = prng.clone();
			// Accepts int or float (e.g. seeded from Time.getRealTime()).
			vm.make_closure(move |seed: DynNumber| p.seed(seed.as_i64()))
		}),
		("seedRandomString", {
			let p = prng.clone();
			vm.make_closure(move |text: &str| p.seed_str(text))
		}),
		// Integer variants: arguments truncate to i64, compare, return i64.
		(
			"min",
			vm.make_closure(|a: AnyInt, b: AnyInt| {
				let (a, b) = min_max_args("Math.min", a, b);
				a.min(b)
			}),
		),
		(
			"max",
			vm.make_closure(|a: AnyInt, b: AnyInt| {
				let (a, b) = min_max_args("Math.max", a, b);
				a.max(b)
			}),
		),
		// Float variants.
		(
			"minf",
			vm.make_closure(|a: DynNumber, b: DynNumber| a.as_f64().min(b.as_f64())),
		),
		(
			"maxf",
			vm.make_closure(|a: DynNumber, b: DynNumber| a.as_f64().max(b.as_f64())),
		),
		// abs is an integer function like min/max: a float truncates first, so
		// abs(0.798) == 0 (probed 2026-10-13; the AI's armor-priority term relies on it).
		// `absf` is the float one. The original binds the C runtime's `abs(int)`.
		("abs", vm.make_closure(|x: DynNumber| x.as_i64().wrapping_abs())),
		("absf", vm.make_closure(|x: Number| x.0.abs())),
		// ceil/floor return FLOATS in BB (verified: actor.updateOverlay does an
		// unguarded `getHitpoints() / getHitpointsMax()` where getHitpointsMax() is
		// `Math.floor(...)`; that survives a 0 denominator only as float division
		// (1/0.0 = inf, then clamped by minf). Squirrel array indexing tointeger()s a
		// float key (sqvm.cpp OT_ARRAY branch), so `arr[Math.floor(x)]` still works.
		("ceil", vm.make_closure(|x: Number| x.0.ceil())),
		("floor", vm.make_closure(|x: Number| x.0.floor())),
		// round returns an INTEGER: `trunc(x + 0.5)` (or `- 0.5` below zero) in f32, as
		// the original computes it (disassembled at `0x5370a0`), f32 rounding included.
		("round", vm.make_closure(|x: Number| round_f32(x.0))),
		// `libm`'s, for the same bits on every OS.
		(
			"pow",
			vm.make_closure(|base: Number, exp: Number| x86_nan(libm::pow(base.0, exp.0), &[base.0, exp.0])),
		),
		// getAngleTo(v1, v2): the compass bearing from v1 to v2 (atan2(dx, dy), so north
		// is 0 and east 90), normalised to [0, 360) and then NEGATED, in f32, as the
		// original computes it (disassembled at `0x537100`): east is -90, north -0.
		(
			"getAngleTo",
			vm.make_closure(|a: Native<Vec2f>, b: Native<Vec2f>| angle_to(&a.0, &b.0)),
		),
	];

	let mut math = SqTable::new(vm);
	for (name, func) in entries {
		math.set(name, func);
	}
	math.set(&overload_key("rand", 0), rand_0);
	math.set(&overload_key("rand", 2), rand_2);
	math.set("rand", rand_dispatch);
	SqTable::root(vm).set("Math", math);
}
