//! A save stream's arguments, and `toHash` as the original's (both disassembled
//! 2026-10-20):
//! - a save stream's string parameter takes any value's `tostring()` text and its bool
//!   parameter any value's truth, as the original's Sqrat bindings do (vanilla's flags
//!   save a value that isn't a number or bool with `writeString`; mod_stronghold 2.18.1
//!   saved an array's address with it), with a warning; its integer writes take a float
//!   as the original's do, cut to the width, and nothing else; the metadata takes only
//!   strings;
//! - `toHash` of a string is its content hash (Squirrel 3.0's, the same in every run),
//!   of an integer or bool the value, of a float the value truncated as an `f32`.
//!
//! Skips without the Steam install.

use std::path::Path;

use bb_engine::harness::{self, GameEngine};
use squirrel::SqTable;

fn eval_string(engine: &GameEngine, expr: &str) -> String {
	engine.run_script(&format!("::__v <- ({expr}).tostring();"), "eval").unwrap_or_else(|e| panic!("{expr}: {e}"));
	SqTable::root(engine.vm()).get::<String>("__v").expect(expr)
}

/// Squirrel 3.0's string hash in its 32-bit build (`_hashstr`: one character a step,
/// the step `(l >> 5) | 1`; MSVC's `char` is signed), as a 32-bit script integer.
fn hash_30(s: &[u8]) -> i64 {
	let mut l = s.len();
	let mut h = l as u32;
	let step = (l >> 5) | 1;
	let mut i = 0;
	while l >= step {
		let c = s[i] as i8 as i16 as u16 as u32;
		h ^= (h << 5).wrapping_add(h >> 2).wrapping_add(c);
		i += 1;
		l -= step;
	}
	h as i32 as i64
}

#[test]
fn to_hash_is_the_originals() {
	let dir = Path::new(harness::STEAM_DATA_DIR);
	if !dir.exists() {
		bb_engine::harness::skip(format!("{} not present", dir.display()));
		return;
	}
	let engine = harness::open_install(dir).expect("open install");
	let long = "abcdefghijklmnopqrstuvwxyz0123456789ABCDEFGHIJ";
	// The original's own values (probed 2026-10-20), and the port agrees.
	for (s, original) in [("abc", 200823), ("", 0), ("a", 128), ("tactical.combat", -350123897), (long, 1001279716)] {
		assert_eq!(hash_30(s.as_bytes()), original, "{s:?}");
	}
	assert_eq!(hash_30(&[0xe9, b't', 0xe9]), 68405824);
	for s in ["abc", "", "a", "tactical.combat", long] {
		assert_eq!(eval_string(&engine, &format!("::toHash(\"{s}\")")), hash_30(s.as_bytes()).to_string(), "{s:?}");
	}
	// A string made at run time hashes as the same text written out.
	assert_eq!(eval_string(&engine, "::toHash(\"ab\" + \"c\")"), hash_30(b"abc").to_string());
	assert_eq!(eval_string(&engine, "::toHash(\"\\xe9t\")"), hash_30(&[0xe9, b't']).to_string(), "signed chars");
	for (expr, want) in [
		("5", "5"),
		("-5", "-5"),
		("true", "1"),
		("false", "0"),
		("null", "0"),
		("5.7", "5"),
		("-5.7", "-5"),
		("16777217.0", "16777216"),
		("1e10", "-2147483648"),
	] {
		assert_eq!(eval_string(&engine, &format!("::toHash({expr})")), want, "toHash({expr})");
	}
	// Anything else: its identity.
	assert_eq!(eval_string(&engine, "(function() { local t = {}; return ::toHash(t) == ::toHash(t); })()"), "true");
	assert_eq!(eval_string(&engine, "::toHash({}) == ::toHash([])"), "false");
}

#[test]
fn save_stream_arguments_convert_as_the_originals() {
	let dir = Path::new(harness::STEAM_DATA_DIR);
	if !dir.exists() {
		bb_engine::harness::skip(format!("{} not present", dir.display()));
		return;
	}
	let engine = harness::open_install(dir).expect("open install");
	harness::boot_menu(&engine).expect("boot the menu");
	harness::prepare_new_campaign(&engine, "rust-engine-test").expect("prepare the campaign");
	harness::start_new_campaign(&engine).expect("startNewCampaign");
	// The world's statistics (a script object that outlives a load) save and load more
	// after their own: every kind of value through every write.
	engine
		.run_script(
			r#"
			::World.State.setPause(true);
			// Vanilla's flags save any other value with writeString (tag_collection.nut).
			::World.Flags.set("bb_probe_null", null);
			::World.Flags.set("bb_probe_table", { A = 1 });
			local st = ::World.Statistics;
			local ser = st.onSerialize, de = st.onDeserialize;
			st.onSerialize <- function( _out )
			{
				ser.call(this, _out);
				// Numbers and the metadata are typed: these raise (and write nothing).
				local refused = 0;
				foreach (bad in [
					@() _out.writeU8("x"), @() _out.writeU16(null),
					@() _out.getMetaData().setString("bb_probe_array", [1]),
					@() _out.getMetaData().setString("bb_probe_int", 42),
				])
				{
					try { bad(); } catch (e) { refused++; }
				}
				::__refused <- refused;
				_out.writeString(::Const.Music.BeastsTracks); // as mod_stronghold 2.18.1 did
				_out.writeString(null);
				_out.writeString(5.5);
				_out.writeString(12);
				_out.writeString(true);
				_out.writeString("text");
				_out.writeBool(1);
				_out.writeBool(0);
				_out.writeBool("");
				_out.writeBool(0.0);
				_out.writeBool(null);
				_out.writeBool([]);
				_out.writeBool(true);
				_out.writeBool(false);
				_out.writeU8(300);
				_out.writeI32(-7.9);
				_out.writeF32(3);
				_out.writeU16(1e10);
				_out.writeI32(1e10);
				_out.getMetaData().setString("bb_probe_string", "42");
				_out.writeString("end");
			};
			st.onDeserialize <- function( _in )
			{
				de.call(this, _in);
				local got = [];
				for (local i = 0; i < 6; i++) got.push(_in.readString());
				for (local i = 0; i < 8; i++) got.push(_in.readBool());
				got.push(_in.readU8());
				got.push(_in.readI32());
				got.push(_in.readF32());
				got.push(_in.readU16());
				got.push(_in.readI32());
				got.push(_in.getMetaData().getString("bb_probe_string"));
				got.push(_in.readString());
				local text = "";
				foreach (v in got) text += v + "|";
				::__loaded <- text;
			};
			::World.State.saveCampaign("bb_probe_sqrat_args");
			::World.State.m.CampaignLoadTime = -100.0;
			::World.State.loadCampaign("bb_probe_sqrat_args");
			"#,
			"save and load",
		)
		.expect("the campaign saves and loads");
	assert_eq!(SqTable::root(engine.vm()).get::<i64>("__refused"), Some(4), "every wrong-typed number or metadata raised");
	let loaded = SqTable::root(engine.vm()).get::<String>("__loaded").expect("loaded");
	let parts: Vec<&str> = loaded.split('|').collect();
	assert!(parts[0].starts_with("(array : 0x"), "an array's text: {loaded}");
	let want = [
		"(null : 0x00000000)", "5.5", "12", "true", "text", // strings: their text (null's probed)
		"true", "false", "true", "false", "false", "true", "true", "false", // bools: their truth
		"44", "-7", "3", // numbers: cut to the width, a float truncated
		"0", "-2147483648", // a float past 32 bits: cvttss2si's -2^31
		"42", // metadata
		"end", // the stream stays in step
	];
	assert_eq!(&parts[1..21], &want[..], "{loaded}");
	// The flags load back as the text they were saved as.
	assert_eq!(eval_string(&engine, "::World.Flags.get(\"bb_probe_null\")"), "(null : 0x00000000)");
	let table = eval_string(&engine, "::World.Flags.get(\"bb_probe_table\")");
	assert!(table.starts_with("(table : 0x"), "a table flag's text: {table}");
}
