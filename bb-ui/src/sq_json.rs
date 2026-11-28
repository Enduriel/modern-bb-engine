//! Squirrel values ↔ [`Json`]: how script data crosses to the browser and back, with
//! the original's conversions (probed 2026-10-13).
//!
//! SQ → JS:
//! - tables become objects; only string keys cross, and entries JS can't hold
//!   (closures, classes, instances, …) are left out. Such a value passed on its own
//!   arrives as `undefined`. In an array it crashes the original ("Array size
//!   mismatch"), so no script does that; we send `null`;
//! - arrays become arrays and **keep their `null` slots** (screens use fixed positions,
//!   e.g. empty paperdoll slots);
//! - floats arrive as the original's 32-bit floats widened (`0.1` →
//!   `0.10000000149011612`), which our f32 math mode already stores;
//! - strings are decoded as UTF-8 (probed 2026-10-14, `probes/text_bytes.*`): a string
//!   that isn't valid UTF-8 (`0xE9.tochar()`, Windows-1252's é) arrives **empty**, and
//!   one with a NUL byte is cut off there. Table keys are assumed to go the same way
//!   (unprobed).
//!
//! JS → SQ:
//! - strings arrive as UTF-8, cut off at a NUL (probed 2026-10-14). A lone UTF-16
//!   surrogate ends the original ("string too long"); here it's U+FFFD (`json.rs`);
//! - **every number becomes an integer, truncated toward zero** (`2.7` → `2`; the
//!   original converts with a 32-bit `cvttsd2si`, so out-of-range values and NaN
//!   become `-2147483648`). Mods that need fractions send strings (MSU does);
//! - objects become tables, arrays arrays; the page's bridge script already turned
//!   `undefined` into `null` and functions into empty arrays, as the original does.

use squirrel::{SQVM, SqArray, SqRef, SqStrongRef, SqTable};

use crate::json::Json;

/// How deep a value is followed before it's cut off as `null`: as deep as the page's
/// values may go the other way. UI data is a few levels deep; the original sends a
/// value 1000 deep whole, and ends at one 10000 deep.
const MAX_DEPTH: usize = crate::json::MAX_DEPTH;

/// The JSON form of a retained Squirrel value; `None` for one JS can't hold (which
/// reaches JS as `undefined`).
pub fn strong_to_json(vm: &SQVM, value: &SqStrongRef) -> Option<Json> {
	convert(&value.get_value::<SqRef>(vm)?, &mut Vec::new())
}

/// The JSON form of a Squirrel value (`null` for one JS can't hold).
pub fn to_json(value: &SqRef) -> Json {
	convert(value, &mut Vec::new()).unwrap_or(Json::Null)
}

/// The JSON form of a value, or `None` for one that doesn't cross. `inside` holds the
/// tables and arrays on the way down to it ([`SqTable::identity`]): one of them met
/// again is a value that holds itself, cut off there as `null`, as one nested too deep
/// is. (Followed instead, a table holding itself twice is two to the depth's power of
/// tables. `asyncCall`'s data never has one: the native refuses it. A `callSQ` method's
/// return value is whatever the script made.) A table met again on another way down,
/// without holding itself, crosses each time, as `JSON.stringify` writes it: a value
/// whose every level holds the next one twice is still two to the depth's power of them.
fn convert(value: &SqRef, inside: &mut Vec<usize>) -> Option<Json> {
	let identity = match value {
		SqRef::Array(array) => Some(array.identity()),
		SqRef::Table(table) => Some(table.identity()),
		_ => None,
	};
	if let Some(identity) = identity {
		if inside.len() >= MAX_DEPTH || inside.contains(&identity) {
			return Some(Json::Null);
		}
		inside.push(identity);
	}
	let json = convert_inside(value, inside);
	if identity.is_some() {
		inside.pop();
	}
	json
}

/// [`convert`] of a value whose own table or array, if it is one, is in `inside`.
fn convert_inside(value: &SqRef, inside: &mut Vec<usize>) -> Option<Json> {
	Some(match value {
		SqRef::Null => Json::Null,
		SqRef::Integer(n) => Json::Int(*n),
		SqRef::Float(f) => Json::Float(*f),
		SqRef::Bool(b) => Json::Bool(*b),
		SqRef::String(_) | SqRef::Bytes(_) => Json::Str(text(value)?),
		SqRef::Array(array) => Json::Array(
			(0..array.len())
				.map(|i| {
					array
						.get_ref(i)
						.and_then(|item| convert(&item, inside))
						.unwrap_or(Json::Null)
				})
				.collect(),
		),
		SqRef::Table(table) => Json::Object(
			table
				.entries()
				.into_iter()
				.filter_map(|(key, value)| Some((text(&key)?, convert(&value, inside)?)))
				.collect(),
		),
		_ => return None,
	})
}

/// The page's string for a script string, as the original converts it: up to the first
/// NUL, and empty if it isn't UTF-8. `None` if `value` isn't a string.
fn text(value: &SqRef) -> Option<String> {
	match value {
		SqRef::String(s) => Some(up_to_nul(s).to_string()),
		SqRef::Bytes(_) => Some(String::new()),
		_ => None,
	}
}

/// `s` up to its first NUL: the original's strings end there both ways.
fn up_to_nul(s: &str) -> &str {
	s.split('\0').next().unwrap_or_default()
}

/// A JS number as the original hands it to a script: truncated toward zero to a
/// 32-bit integer (`cvttsd2si`), whose "integer indefinite" result for NaN and
/// out-of-range values is `-2147483648`.
fn js_number(f: f64) -> i64 {
	if f.is_finite() && f > -2_147_483_649.0 && f < 2_147_483_648.0 {
		f.trunc() as i64
	} else {
		i32::MIN as i64
	}
}

/// Build the Squirrel value for `json` (new tables/arrays in `vm`).
pub fn from_json<'vm>(vm: &'vm SQVM, json: &Json) -> SqRef<'vm> {
	match json {
		Json::Null => SqRef::Null,
		Json::Bool(b) => SqRef::Bool(*b),
		Json::Int(n) => SqRef::Integer(js_number(*n as f64)),
		Json::Float(f) => SqRef::Integer(js_number(*f)),
		Json::Str(s) => SqRef::String(up_to_nul(s).to_string()),
		Json::Array(items) => {
			let mut array = SqArray::new(vm);
			for item in items {
				array.push(from_json(vm, item));
			}
			SqRef::Array(array)
		}
		Json::Object(entries) => {
			let mut table = SqTable::new(vm);
			for (key, value) in entries {
				table.set(up_to_nul(key), from_json(vm, value));
			}
			SqRef::Table(table)
		}
	}
}

#[cfg(test)]
mod tests {
	use squirrel::{SQVM, SqStrongRef, SqTable};

	use super::{from_json, strong_to_json, to_json};
	use crate::json::Json;

	fn global(vm: &SQVM, name: &str) -> SqStrongRef {
		SqTable::root(vm).get::<SqStrongRef>(name).expect("global")
	}

	#[test]
	fn arrays_keep_null_slots_and_tables_become_objects() {
		let vm = SQVM::new(1024);
		vm.run_script(r#"::v <- [null, 1, 2.5, "x", { a = true }, null];"#, "t")
			.unwrap();
		let json = strong_to_json(&vm, &global(&vm, "v")).unwrap();
		assert_eq!(json.to_text(), r#"[null,1,2.5,"x",{"a":true},null]"#);
	}

	#[test]
	fn strings_cross_as_utf8_up_to_a_nul() {
		let vm = SQVM::new(1024);
		vm.run_script(
			r#"local c = @(n) n.tochar(); ::v <- [c(0xC3) + c(0xA9), c(0xE9), "a" + c(0) + "b", "x"];"#,
			"t",
		)
		.unwrap();
		let json = strong_to_json(&vm, &global(&vm, "v")).unwrap();
		assert_eq!(json.to_text(), r#"["é","","a","x"]"#);
	}

	#[test]
	fn page_strings_end_at_a_nul() {
		let vm = SQVM::new(1024);
		let json = Json::parse(r#"["a\u0000b", "\u00e9"]"#).unwrap();
		let mut root = SqTable::root(&vm);
		root.set("t", from_json(&vm, &json));
		assert_eq!(
			strong_to_json(&vm, &global(&vm, "t")).unwrap().to_text(),
			r#"["a","é"]"#
		);
	}

	#[test]
	fn only_string_keys_and_plain_values_cross() {
		let vm = SQVM::new(1024);
		vm.run_script(
			r#"::v <- { f = function() {}, [3] = "three", s = "kept" };"#,
			"t",
		)
		.unwrap();
		let json = strong_to_json(&vm, &global(&vm, "v")).unwrap();
		assert_eq!(json.to_text(), r#"{"s":"kept"}"#);
	}

	/// A `callSQ` method may return a table that holds itself, more than once: each way
	/// back is cut as `null`, so such a value no longer takes two to the depth's power
	/// of steps. A table it only shares, without a way back, crosses each time.
	#[test]
	fn a_value_holding_itself_is_cut_where_it_comes_back() {
		let vm = SQVM::new(1024);
		vm.run_script(
			r#"
			::v <- { n = 1, list = [], inner = {} };
			::v.a <- ::v;
			::v.b <- ::v;
			::v.list.push(::v.list);
			::v.list.push(::v);
			::v.inner.up <- ::v;
			// The same table twice, without a way back, crosses twice.
			local shared = { s = 2 };
			::v.one <- shared;
			::v.two <- shared;
			"#,
			"t",
		)
		.unwrap();
		let json = to_json(&SqTable::root(&vm).get_ref("v").unwrap());
		let field = |name: &str| json.get(name).map(Json::to_text).unwrap_or_default();
		assert_eq!(field("n"), "1");
		assert_eq!((field("a"), field("b")), ("null".to_string(), "null".to_string()));
		assert_eq!(field("list"), "[null,null]");
		assert_eq!(field("inner"), r#"{"up":null}"#);
		assert_eq!((field("one"), field("two")), (r#"{"s":2}"#.to_string(), r#"{"s":2}"#.to_string()));
		assert_eq!(strong_to_json(&vm, &global(&vm, "v")), Some(json));
	}

	/// A value as deep as either way allows goes round, page to script and back, in an
	/// eighth of the game thread's stack (8 MiB on every system; unoptimised code takes
	/// half); a script's value one level deeper is cut there.
	#[test]
	fn the_deepest_values_cross_on_a_small_stack() {
		let round_trip = || {
			let depth = crate::json::MAX_DEPTH;
			let vm = SQVM::new(1024);
			for (open, close) in [("[", "]"), (r#"{"a":"#, "}")] {
				let text = format!("{}1{}", open.repeat(depth), close.repeat(depth));
				let json = Json::parse(&text).expect("as deep as the page may send");
				let value = from_json(&vm, &json);
				assert_eq!(to_json(&value).to_text(), text);
			}
			vm.run_script(&format!("local v = 1; for (local i = 0; i <= {depth}; i++) v = [v]; ::deep <- v;"), "t")
				.unwrap();
			let cut = strong_to_json(&vm, &global(&vm, "deep")).unwrap().to_text();
			assert_eq!(cut, format!("{}null{}", "[".repeat(depth), "]".repeat(depth)));
		};
		let stack = if cfg!(debug_assertions) { 4 } else { 1 } << 20;
		std::thread::Builder::new().stack_size(stack).spawn(round_trip).unwrap().join().unwrap();
	}

	#[test]
	fn js_numbers_arrive_as_truncated_integers() {
		let vm = SQVM::new(1024);
		let json =
			Json::parse(r#"[7, [1, 2.0, 2.7, -2.7], {"name": "x", "n": null}, 1e10]"#).unwrap();
		let value = from_json(&vm, &json);
		SqTable::root(&vm).set("w", value);
		vm.run_script(
			r#"
			assert(typeof ::w[0] == "integer");
			assert(::w[1][2] == 2 && typeof ::w[1][2] == "integer");
			assert(::w[1][3] == -2);
			assert(::w[2].name == "x" && ::w[2].n == null);
			assert(::w[3] == -2147483648);
			"#,
			"t",
		)
		.unwrap();
		let back = to_json(&SqTable::root(&vm).get_ref("w").unwrap());
		assert_eq!(back.as_array().unwrap()[1].to_text(), "[1,2,2,-2]");
	}
}
