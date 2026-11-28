use super::*;
use crate::SQVM;

/// The code of the first function in `source`.
fn function_code(source: &str) -> Code {
	let vm = SQVM::new(1024);
	let bytes = vm.compile(source, "scripts/test.nut").expect("compiles").write_closure(&vm).expect("writes");
	Code::decode(&decode(&bytes).unwrap().functions[0]).unwrap()
}

fn all(code: &Code, op: Op) -> Vec<usize> {
	(0..code.len()).filter(|&i| code.get(i).unwrap().op == op).collect()
}

fn calls(code: &Code) -> Vec<usize> {
	(0..code.len()).filter(|&i| matches!(code.get(i).unwrap().op, Op::Call | Op::TailCall)).collect()
}

#[test]
fn a_method_call_gives_its_name_and_registers() {
	let code = function_code("function f(_x, _y) { return this.m.Tile.spawn(_x, _y == 1, 3); }");
	let prep = all(&code, Op::PrepCallK)[0];
	let call = code.call(prep).expect("a call");
	assert_eq!(code.call(call.call), Some(call.clone()), "the same from the Call");
	assert_eq!(call.name.as_deref(), Some("spawn"));
	assert_eq!(call.load, Some(prep));
	assert_eq!(call.args.len(), 3);
	assert_eq!(code.get(call.call).unwrap().op, Op::TailCall, "a `return f()`");
	let writer = |k: usize| code.last_write(call.args[k], call.call).map(|w| code.get(w).unwrap().op);
	assert_eq!(writer(0), Some(Op::Move));
	assert_eq!(writer(1), Some(Op::Eq));
	assert_eq!(writer(2), Some(Op::LoadInt));
}

#[test]
fn a_global_call_is_named_too() {
	let code = function_code("function f() { ::print(1); }");
	let call = code.call(calls(&code)[0]).unwrap();
	assert_eq!(call.name.as_deref(), Some("print"));
	assert_eq!(call.result, None);
}

#[test]
fn a_value_from_two_paths_has_no_last_write() {
	let code = function_code("function f(_x) { return ::g(_x ? 1 : 2); }");
	let call = code.call(calls(&code)[0]).unwrap();
	assert_eq!(call.name.as_deref(), Some("g"), "the function itself is straight-line");
	assert_eq!(code.last_write(call.args[0], call.call), None);
}

#[test]
fn a_loop_that_writes_later_hides_the_earlier_write() {
	let code = function_code("function f() { local r = 0; for (local i = 0; i < 3; i++) { ::g(r); r = 1; } }");
	let call = code.call(calls(&code)[0]).unwrap();
	let r = code.register_of("r", call.call).unwrap();
	assert_eq!(code.last_write(r, call.call), None, "the back jump brings r = 1 round");
	// Before the loop starts, the write is plain.
	let zero = (0..code.len()).find(|&i| code.get(i).unwrap().op == Op::LoadInt && code.get(i).unwrap().arg0 == r).unwrap();
	assert_eq!(code.last_write(r, zero + 1), Some(zero));
	assert!(!code.is_jump_target(zero + 1));
}

#[test]
fn nothing_writes_a_parameter() {
	let code = function_code("function f(_x) { return _x; }");
	assert_eq!(code.last_write(1, code.len() - 1), None);
	assert_eq!(code.call(0), None);
}

/// The call of the function named `name`.
fn call_named(code: &Code, name: &str) -> Call {
	calls(code).into_iter().filter_map(|i| code.call(i)).find(|c| c.name.as_deref() == Some(name)).expect("a call of that name")
}

#[test]
fn a_caught_exception_has_no_last_write() {
	let code = function_code("function f(x) { local y = 7; ::print(y); try { x = 1; } catch (e) { ::h(e); } }");
	let call = call_named(&code, "h");
	let e = code.register_of("e", call.call).unwrap();
	assert_eq!(code.last_write(e, call.call), None, "the handler's landing writes e: the exception");
}


#[test]
fn a_local_a_closure_captures_has_no_last_write() {
	let code = function_code("function f() { local r = 1; local c = function() { r = 2; }; c(); ::g(r); }");
	let call = call_named(&code, "g");
	let r = code.register_of("r", call.call).unwrap();
	assert_eq!(code.last_write(r, call.call), None, "c() writes r through its outer");
}

#[test]
fn a_call_overwrites_the_registers_of_its_frame() {
	let code = function_code("function f() { ::g(1); return 0; }");
	let call = code.call(calls(&code)[0]).unwrap();
	let arg = call.args[0];
	assert_eq!(code.last_write(arg, call.call).map(|w| code.get(w).unwrap().op), Some(Op::LoadInt));
	assert_eq!(code.last_write(arg, call.call + 1), None, "g's frame starts at its this");
}

#[test]
fn a_call_through_a_local_has_no_name() {
	// The name is the local's, and renaming its load would change every use of it.
	let code = function_code("function f() { local g = this.foo; g(); g(1); }");
	for i in calls(&code) {
		let call = code.call(i).unwrap();
		assert_eq!(call.name, None, "{call:?}");
		assert_eq!(call.load.map(|l| code.get(l).unwrap().op), Some(Op::GetK));
	}
	let code = function_code("function f() { local s = \"foo\"; s(); }");
	assert_eq!(code.call(calls(&code)[0]).unwrap().name, None);
}


#[test]
fn a_prep_without_its_call_has_no_call() {
	let mut code = function_code("function f() { this.a(); this.b(); }");
	let preps = all(&code, Op::PrepCallK);
	let a = code.call(preps[0]).unwrap();
	assert_eq!(code.call(preps[1]).unwrap().function, a.function, "both calls use the same registers");
	code.remove(a.call).unwrap();
	assert_eq!(code.call(preps[0]), None, "b's prep writes them again before the next call");
}

#[test]
fn a_call_from_its_prep_is_loaded_by_it() {
	let mut code = function_code("function f(_x) { if (_x) { ::print(0); } this.m(1); }");
	let prep = all(&code, Op::PrepCallK).into_iter().find(|&p| code.call(p).unwrap().name.as_deref() == Some("m")).unwrap();
	// A jump past the prep: from the Call, the function could come from another path.
	code.retarget(prep, prep + 1).unwrap();
	let call = code.call(prep).unwrap();
	assert_eq!(code.call(call.call).unwrap().load, None);
	assert_eq!(call.load, Some(prep));
	assert_eq!(call.name.as_deref(), Some("m"));
}
