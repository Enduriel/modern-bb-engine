//! A call whose frame needs more stack than there is.
//!
//! The VM writes a call's default parameters (and its varargs' array) into the new
//! frame. It used to grow the stack only after those writes, so with the stack near
//! its end they went past it, a heap overflow that a normal build doesn't show. Its
//! fault shows under AddressSanitizer with the `SQ_ASAN` recipe on
//! `squirrel-sys/build.rs`: `SQ_ASAN=1 RUSTFLAGS="-Clink-arg=-fsanitize=address
//! -Clink-arg=-lasan" cargo test -p squirrel --lib start_call_tests`, run with
//! `LD_PRELOAD=$(gcc -print-file-name=libasan.so) ASAN_OPTIONS=detect_leaks=0`.

use crate::SQVM;

/// A function of 200 default parameters called with only the first, from deep in a
/// recursion: its frame is larger than what is left of the stack.
#[test]
fn default_parameters_past_the_end_of_the_stack() {
	let vm = SQVM::new(64);
	let params: Vec<String> = (0..200).map(|n| format!("p{n} = {n}")).collect();
	let source = format!(
		"function f(a, {}) {{ return a + p0 + p199; }}
		function r(n) {{ if (n == 0) {{ local x = f(1); return x; }} local y = r(n - 1); return y; }}
		::out <- r(100);",
		params.join(", ")
	);
	vm.run_script(&source, "start_call_tests").expect("runs");
	assert_eq!(crate::SqTable::root(&vm).get::<i64>("out"), Some(200), "1 + 0 + 199: the defaults were written");
}

/// Varargs, whose array the VM puts in the new frame before entering it as it does the
/// defaults, in a frame that grows the stack.
#[test]
fn varargs_past_the_end_of_the_stack() {
	let vm = SQVM::new(64);
	let locals: Vec<String> = (0..200).map(|n| format!("local l{n} = {n};")).collect();
	let source = format!(
		"function f(a, ...) {{ {} return a + vargv.len() + l199; }}
		function r(n) {{ if (n == 0) {{ local x = f(1, 2, 3); return x; }} local y = r(n - 1); return y; }}
		::out <- r(100);",
		locals.join(" ")
	);
	vm.run_script(&source, "start_call_tests").expect("runs");
	assert_eq!(crate::SqTable::root(&vm).get::<i64>("out"), Some(202), "1 + 2 + 199");
}
