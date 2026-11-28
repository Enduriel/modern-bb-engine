//! Compiled scripts no compiler writes: what a damaged or hostile `.cnut` may hold.

use super::{HEAD, MAX_FUNCTION_NESTING, PART, TAG_FAFA, TAIL, transcode_cnut};

/// `OT_NULL`: an object with no data after its tag.
const NULL: u32 = 0x0100_0001;
/// `_OP_RETURN`; with `_arg0` 0xFF it returns null.
const RETURN: u8 = 0x17;

fn u32le(out: &mut Vec<u8>, v: u32) {
	out.extend_from_slice(&v.to_le_bytes());
}

fn header() -> Vec<u8> {
	let mut out = TAG_FAFA.to_le_bytes().to_vec();
	for v in [HEAD, 1, 4, 4] {
		u32le(&mut out, v);
	}
	out
}

/// A script of empty functions, each nested in the one before: `depth` of them, the
/// script's top level included. 101 bytes a function.
fn nested(depth: usize) -> Vec<u8> {
	let mut out = header();
	for level in 0..depth {
		// Its start, source name and name, then its counts: `this`, one instruction and
		// a nested function.
		for v in [PART, NULL, NULL, PART, 0, 1, 0, 0, 0, 0, 1, u32::from(level + 1 < depth)] {
			u32le(&mut out, v);
		}
		// Its sections, the nested functions' last: no literals, `this` (unnamed), nothing
		// until its one instruction, `return null`.
		u32le(&mut out, PART);
		u32le(&mut out, PART);
		u32le(&mut out, NULL);
		for _ in 0..5 {
			u32le(&mut out, PART);
		}
		let mut ret = [0, 0, 0, 0, RETURN, 0xFF, 0, 0];
		crate::crypt::encrypt_chunk(&mut ret); // a block of the stream, as the game writes it
		out.extend_from_slice(&ret);
		u32le(&mut out, PART);
	}
	for _ in 0..depth {
		u32le(&mut out, 2); // _stacksize
		out.push(0); // _bgenerator
		u32le(&mut out, 0); // _varparams
	}
	u32le(&mut out, TAIL);
	out
}

#[test]
fn functions_nest_as_deep_as_the_limit_and_no_deeper() {
	let deepest = transcode_cnut(&nested(MAX_FUNCTION_NESTING)).expect("at the limit");
	let vm = squirrel::SQVM::new(1024);
	vm.load_closure(&deepest).expect("the VM loads it");
	let error = transcode_cnut(&nested(MAX_FUNCTION_NESTING + 1)).unwrap_err();
	assert_eq!(error, format!("functions nested deeper than {MAX_FUNCTION_NESTING}"));
}

#[test]
fn a_chain_of_functions_deeper_than_the_stack_is_an_error() {
	// 8.9 MB: a frame of the transcoder per function overflows any thread's stack.
	let error = transcode_cnut(&nested(100_000)).unwrap_err();
	assert_eq!(error, format!("functions nested deeper than {MAX_FUNCTION_NESTING}"));
}

#[test]
fn a_string_length_of_2_gb_or_more_is_an_error() {
	// The script's source name: a string (`OT_STRING`) whose length's top bit is set.
	let mut cnut = header();
	for v in [PART, 0x0800_0010, 0x8000_0000] {
		u32le(&mut cnut, v);
	}
	assert_eq!(transcode_cnut(&cnut).unwrap_err(), "negative string length in cnut: -2147483648");
}

