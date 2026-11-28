use super::*;
use super::code::Code;
use super::verify::{VerifyError, verify};
use crate::SQVM;

/// `source` compiled by the VM, as the stream `write_closure` gives.
fn compiled(vm: &SQVM, source: &str) -> Vec<u8> {
	vm.compile(source, "scripts/test.nut").expect("compiles").write_closure(vm).expect("writes")
}

const CLASS_SCRIPT: &str = r#"
	this.slash <- this.inherit("scripts/skills/skill", {
		m = { Chance = 0.25, Name = "Slash" },
		function create() {
			this.m.Chance = 0.25;
		}
		function onUse( _user, _targetTile ) {
			local helper = { function bar() { return 1; } };
			local f = function ( _a ) { return _a * 2; };
			local g = @( _b ) _b + 1;
			function bar() { return 2; }
			return f(helper.bar()) + g(bar());
		}
		function onUse2() {}
	});
"#;

#[test]
fn decode_then_encode_gives_back_the_same_bytes() {
	let vm = SQVM::new(1024);
	for source in [CLASS_SCRIPT, "return 1;", "local a = [1, 2.5, true, null, \"x\"]; foreach (v in a) {} function gen() { yield 1; } function va(...) { return vargv.len(); }"] {
		let bytes = compiled(&vm, source);
		let proto = decode(&bytes).expect("decodes");
		assert_eq!(encode(&proto), bytes);
	}
}

#[test]
fn decodes_names_literals_and_nesting() {
	let vm = SQVM::new(1024);
	let main = decode(&compiled(&vm, CLASS_SCRIPT)).unwrap();
	assert_eq!(main.name, Constant::string("main"));
	assert_eq!(main.source_name, Constant::string("scripts/test.nut"));
	let names: Vec<_> = main.functions.iter().map(|f| f.name_text()).collect();
	assert_eq!(names, [Some("create".into()), Some("onUse".into()), Some("onUse2".into())]);
	assert!(main.literals.contains(&Constant::Float(0.25)));
	let on_use = &main.functions[1];
	assert_eq!(on_use.parameters, [Constant::string("this"), Constant::string("_user"), Constant::string("_targetTile")]);
	// The `bar` in the local table and the local `bar`, then the two anonymous ones,
	// in source order.
	let inner: Vec<_> = on_use.functions.iter().map(|f| f.name_text()).collect();
	assert_eq!(inner, [Some("bar".into()), None, None, Some("bar".into())]);
}

#[test]
fn paths_resolve_by_name_index_and_anonymous_index() {
	let vm = SQVM::new(1024);
	let main = decode(&compiled(&vm, CLASS_SCRIPT)).unwrap();
	let at = |path: &str| FunctionPath::parse(path).and_then(|p| p.resolve(&main).map(|f| f.parameters.clone()));
	assert_eq!(at("create").unwrap(), [Constant::string("this")]);
	assert_eq!(at("onUse.#0").unwrap()[1], Constant::string("_a"));
	assert_eq!(at("onUse.#1").unwrap()[1], Constant::string("_b"));
	assert_eq!(FunctionPath::parse("").unwrap().resolve(&main).unwrap().name, Constant::string("main"));
	// `bar#1` is the local function, the second `bar` in source order.
	let line = |path: &str| FunctionPath::parse(path).unwrap().resolve(&main).unwrap().first_line();
	assert_eq!((line("onUse.bar#0"), line("onUse.bar#1")), (8, 11));
}

#[test]
fn an_ambiguous_path_lists_the_candidates() {
	let vm = SQVM::new(1024);
	let main = decode(&compiled(&vm, CLASS_SCRIPT)).unwrap();
	let err = FunctionPath::parse("onUse.bar").unwrap().resolve(&main).unwrap_err();
	let PathError::Ambiguous { candidates, .. } = &err else { panic!("{err}") };
	let paths: Vec<_> = candidates.iter().map(|c| c.path.as_str()).collect();
	assert_eq!(paths, ["onUse.bar#0", "onUse.bar#1"]);
	assert!(err.to_string().contains("onUse.bar#1 (line"), "{err}");
}

#[test]
fn a_missing_path_names_what_is_there() {
	let vm = SQVM::new(1024);
	let main = decode(&compiled(&vm, CLASS_SCRIPT)).unwrap();
	let err = FunctionPath::parse("onUse.nothing").unwrap().resolve(&main).unwrap_err();
	let message = err.to_string();
	assert!(message.contains("\"onUse\" has no function \"nothing\""), "{message}");
	assert!(message.contains("onUse.#0 (line"), "{message}");
	assert!(matches!(FunctionPath::parse("onUse.#5").unwrap().resolve(&main), Err(PathError::NotFound { .. })));
	assert!(matches!(FunctionPath::parse("create#1").unwrap().resolve(&main), Err(PathError::NotFound { .. })));
}

#[test]
fn bad_path_syntax_is_an_error() {
	for bad in ["a..b", ".a", "a.", "a#", "a#x", "1a", "a/b", "a-b"] {
		assert!(matches!(FunctionPath::parse(bad), Err(PathError::Syntax { .. })), "{bad}");
	}
}

#[test]
fn listing_gives_every_function_with_a_path_that_resolves_to_it() {
	let vm = SQVM::new(1024);
	let main = decode(&compiled(&vm, CLASS_SCRIPT)).unwrap();
	let list = list_functions(&main);
	let paths: Vec<_> = list.iter().map(|e| e.path.as_str()).collect();
	assert_eq!(paths, ["create", "onUse", "onUse.bar#0", "onUse.#0", "onUse.#1", "onUse.bar#1", "onUse2"]);
	assert_eq!(list[1].params, ["this", "_user", "_targetTile"]);
	assert_eq!(list[1].line, 7);
	for entry in &list {
		let f = FunctionPath::parse(&entry.path).unwrap().resolve(&main).unwrap();
		assert_eq!(f.first_line(), entry.line, "{}", entry.path);
	}
}

#[test]
fn corrupt_streams_are_errors_not_panics() {
	let vm = SQVM::new(1024);
	let bytes = compiled(&vm, CLASS_SCRIPT);
	for cut in [0, 1, 2, 10, bytes.len() / 2, bytes.len() - 1] {
		assert!(decode(&bytes[..cut]).is_err(), "cut at {cut}");
	}
	let mut extra = bytes.clone();
	extra.push(0);
	assert!(decode(&extra).is_err());
	// Every single-byte flip either decodes or is an error; none panics.
	for i in 0..bytes.len() {
		let mut flipped = bytes.clone();
		flipped[i] ^= 0xFF;
		let _ = decode(&flipped);
	}
}

#[test]
fn an_encoded_stream_loads_and_runs_with_a_changed_literal() {
	let vm = SQVM::new(1024);
	let mut main = decode(&compiled(&vm, "return 0.25 * 4;")).unwrap();
	let slot = main.literals.iter().position(|c| *c == Constant::Float(0.25)).unwrap();
	main.literals[slot] = Constant::Float(0.5);
	let closure = vm.load_closure(&encode(&main)).unwrap();
	assert_eq!(closure.call_ret::<f64, _>(&vm, ()).unwrap(), Some(2.0));
}

/// Every function in a script, depth first.
fn all_functions(root: &FunctionProto) -> Vec<&FunctionProto> {
	let mut out = vec![root];
	let mut i = 0;
	while i < out.len() {
		let f = out[i];
		out.extend(f.functions.iter());
		i += 1;
	}
	out
}

#[test]
fn code_decodes_and_encodes_back_unchanged() {
	let vm = SQVM::new(1024);
	let source = format!("{CLASS_SCRIPT} try {{ foreach (k, v in {{a = 1}}) {{ if (v > 0 && k != \"b\" || v) continue; }} }} catch (e) {{ throw e; }} function gen() {{ yield 1; }} foreach (x in gen()) {{}}");
	let main = decode(&compiled(&vm, &source)).unwrap();
	for f in all_functions(&main) {
		let code = Code::decode(f).unwrap();
		assert_eq!(&code.encode().unwrap(), f);
	}
}

/// Run `source` (returning a value) after `edit` changed its top-level code.
fn run_edited(source: &str, edit: impl FnOnce(&mut Code)) -> Option<i64> {
	let vm = SQVM::new(1024);
	let mut main = decode(&compiled(&vm, source)).unwrap();
	let mut code = Code::decode(&main).unwrap();
	edit(&mut code);
	main = code.encode().unwrap();
	vm.load_closure(&encode(&main)).unwrap().call_ret::<i64, _>(&vm, ()).unwrap()
}

#[test]
fn inserting_keeps_jumps_on_their_instructions() {
	// A loop: inserting before the loop's condition doesn't break its jumps.
	let source = "local n = 0; for (local i = 0; i < 5; i++) { n += i; } return n;";
	assert_eq!(run_edited(source, |_| {}), Some(10));
	// The loop's exit jumps straight to the `return`: inserted before it, the new code is
	// skipped until the jump is sent to it.
	let double = |retarget: bool| move |code: &mut Code| {
		// `return n` -> `n = n * 2; return n` (n is register 1 here, the first local).
		let ret = (0..code.len()).find(|&i| code.get(i).unwrap().op == Op::Return).unwrap();
		let n = code.get(ret).unwrap().arg1 as u8;
		let two = code.add_literal(Constant::Integer(2));
		let tmp = code.alloc_temp().unwrap();
		code.insert_before(ret, vec![Instr::new(Op::Load, tmp, two, 0, 0), Instr::new(Op::Mul, n, i32::from(n), tmp, 0)]).unwrap();
		if retarget {
			code.retarget(ret + 2, ret).unwrap();
		}
	};
	assert_eq!(run_edited(source, double(false)), Some(10));
	assert_eq!(run_edited(source, double(true)), Some(20));
}

#[test]
fn removing_an_instruction_hands_its_jumps_on() {
	// `if (x) n = 1; n = n + 10` with the `n = 1` removed: the jump past it lands on what follows.
	let source = "local x = false; local n = 5; if (x) { n = 1; } n = n + 10; return n;";
	let out = run_edited(source, |code| {
		let i = (0..code.len()).find(|&i| code.get(i).unwrap().op == Op::LoadInt && code.get(i).unwrap().arg1 == 1).unwrap();
		code.remove(i).unwrap();
	});
	assert_eq!(out, Some(15));
}

#[test]
fn inserted_code_reports_the_line_it_was_put_before() {
	let vm = SQVM::new(1024);
	let main = decode(&compiled(&vm, "local a = 1;\nlocal b = 2;\nreturn a + b;")).unwrap();
	let mut code = Code::decode(&main).unwrap();
	let i = (0..code.len()).find(|&i| code.line_of(i) == 3).unwrap();
	code.insert_before(i, vec![Instr::new(Op::LoadNulls, 0, 0, 0, 0)]).unwrap();
	assert_eq!(code.line_of(i), 3);
	assert_eq!(code.line_of(i + 1), 3);
	code.insert_after(i - 1, vec![Instr::new(Op::LoadNulls, 0, 0, 0, 0)]).unwrap();
	assert_eq!(code.line_of(i), 2, "after an instruction: its line");
}

#[test]
fn register_of_finds_parameters_and_live_locals() {
	let vm = SQVM::new(1024);
	let main = decode(&compiled(&vm, "function f(_a, _b) { local c = _a + _b; return c; }")).unwrap();
	let code = Code::decode(&main.functions[0]).unwrap();
	assert_eq!(code.register_of("this", 0), Some(0));
	assert_eq!(code.register_of("_b", 0), Some(2));
	let ret = (0..code.len()).find(|&i| code.get(i).unwrap().op == Op::Return).unwrap();
	assert_eq!(code.register_of("c", ret), Some(3));
	assert_eq!(code.register_of("nothing", ret), None);
}

#[test]
fn disassembly_names_operands() {
	let vm = SQVM::new(1024);
	let main = decode(&compiled(&vm, CLASS_SCRIPT)).unwrap();
	let text = disasm::disassemble(&Code::decode(&main.functions[0]).unwrap());
	assert!(text.starts_with("function create(this): "), "{text}");
	assert!(text.contains("lit") && text.contains("(0.25)"), "{text}");
	assert!(text.contains("Return"), "{text}");
}

/// The top-level code of `source`, decoded.
fn main_of(source: &str) -> FunctionProto {
	let vm = SQVM::new(1024);
	decode(&compiled(&vm, source)).unwrap()
}

/// `main` with `edit` applied to its code, then verified.
fn verify_edited(source: &str, edit: impl FnOnce(&mut Code)) -> Result<(), VerifyError> {
	let mut code = Code::decode(&main_of(source)).unwrap();
	edit(&mut code);
	verify(&code.encode().unwrap())
}

const RICH: &str = r#"
	local t = { a = 1, b = [1, 2.5, "x"] };
	local n = 0;
	foreach (k, v in t) { n++; }
	try { throw "x"; } catch (e) { n += 1; }
	function gen() { yield 1; yield 2; }
	foreach (x in gen()) { n += x; }
	local f = function (_a, _b = 2) { return _a * _b; };
	class C { x = 1; function get() { return this.x; } }
	return n + f(3) + C().get();
"#;

#[test]
fn the_verifier_accepts_what_the_compiler_makes() {
	let main = main_of(RICH);
	for f in all_functions(&main) {
		verify(f).unwrap_or_else(|e| panic!("{:?}: {e}", f.name));
	}
}

/// The first instruction with `op` in `code`.
fn first(code: &Code, op: Op) -> usize {
	(0..code.len()).find(|&i| code.get(i).unwrap().op == op).unwrap_or_else(|| panic!("no {op:?}"))
}

#[test]
fn the_verifier_rejects_operands_outside_the_function() {
	let reject = |edit: &dyn Fn(&mut Code), why: &str| {
		let err = verify_edited(RICH, edit).expect_err(why);
		assert!(err.message.contains(why), "{why}: {err}");
	};
	reject(&|c| { let i = first(c, Op::Add); let ss = c.stack_size as u8; c.get_mut(i).unwrap().arg0 = ss; }, "a register outside");
	reject(&|c| { let i = first(c, Op::Load); c.get_mut(i).unwrap().arg1 = 10_000; }, "a literal outside");
	reject(&|c| { let i = first(c, Op::Closure); c.get_mut(i).unwrap().arg1 = 99; }, "a nested function outside");
	reject(&|c| { let i = first(c, Op::Call); c.get_mut(i).unwrap().arg3 = 200; }, "its arguments");
	reject(&|c| { let i = first(c, Op::Call); c.get_mut(i).unwrap().arg3 = 0; }, "no arguments");
	reject(&|c| { let i = first(c, Op::LoadInt); c.insert_after(i, vec![Instr::new(Op::LoadNulls, 0, 300, 0, 0)]).unwrap(); }, "the registers it clears");
	reject(&|c| { let i = first(c, Op::LoadInt); c.insert_after(i, vec![Instr::new(Op::LoadFloat, 1, 0, 0, 0)]).unwrap(); }, "LoadFloat");
	reject(&|c| { let i = first(c, Op::LoadInt); c.insert_after(i, vec![Instr::new(Op::Cmp, 1, 1, 1, 1)]).unwrap(); }, "doesn't handle");
	reject(&|c| { let i = first(c, Op::LoadInt); c.insert_after(i, vec![Instr::new(Op::GetOuter, 1, 0, 0, 0)]).unwrap(); }, "an outer value outside");
	reject(&|c| c.stack_size = 1, "can't hold");
}

#[test]
fn the_verifier_rejects_bad_control_flow() {
	// Running off the end (the implicit `return` at the end removed).
	let err = verify_edited("local a = 1; a++;", |c| {
		let last = c.len() - 1;
		c.remove(last).unwrap();
	})
	.expect_err("falls off the end");
	assert!(err.message.contains("past the function's last instruction"), "{err}");
	// A trap never popped before a return.
	let err = verify_edited(RICH, |c| {
		c.insert_before(0, vec![Instr::new(Op::PushTrap, 0, 0, 0, 0)]).unwrap();
		let target = c.id(1);
		c.get_mut(0).unwrap().jump = target;
	})
	.expect_err("unbalanced");
	assert!(err.message.contains("trap"), "{err}");
	// More pops than pushes.
	let err = verify_edited(RICH, |c| c.insert_before(0, vec![Instr::new(Op::PopTrap, 1, 0, 0, 0)]).map(|_| ()).unwrap()).expect_err("over-pop");
	assert!(err.message.contains("pops 1 trap(s) with 0 pushed"), "{err}");
}

#[test]
fn a_raw_jump_outside_the_function_is_rejected() {
	let mut main = main_of(RICH);
	let i = main.instructions.iter().position(|r| r.op == Op::Jmp as u8).unwrap();
	main.instructions[i].arg1 = 10_000;
	assert!(verify(&main).unwrap_err().message.contains("outside the function"));
}

#[test]
fn nested_functions_must_read_inside_the_frame() {
	let mut main = main_of(RICH);
	let f = main.functions.iter().position(|f| !f.default_params.is_empty()).unwrap();
	main.functions[f].default_params[0] = main.stack_size;
	assert!(verify(&main).unwrap_err().message.contains("default parameter"));
}

#[test]
fn the_verifier_rejects_yield_outside_a_generator_and_huge_reservations() {
	let err = verify_edited("local a = 1;", |c| c.insert_before(0, vec![Instr::new(Op::Yield, 0xFF, 0xFF, 0, 0)]).map(|_| ()).unwrap()).unwrap_err();
	assert!(err.message.contains("isn't a generator"), "{err}");
	let err = verify_edited("local a = [];", |c| {
		let i = first(c, Op::NewObj);
		c.get_mut(i).unwrap().arg1 = -1;
	})
	.unwrap_err();
	assert!(err.message.contains("NewObj reserving -1"), "{err}");
}

/// What running `main` (as it is after `edit`) raises, without the verifier.
fn run_unverified(source: &str, edit: impl FnOnce(&mut Code)) -> Result<(), String> {
	let mut vm = SQVM::new(1024);
	vm.set_print_handler(|_| {});
	let mut code = Code::decode(&decode(&compiled(&vm, source)).unwrap()).unwrap();
	edit(&mut code);
	// SAFETY: the edits these tests make are ones the VM itself checks.
	unsafe { vm.load_closure_unchecked(&encode(&code.encode().unwrap())) }.unwrap().call(&vm, ())
}

#[test]
fn the_vm_checks_the_types_append_and_post_foreach_assume() {
	// The VM itself, not the verifier: these need a value's type to catch.
	let err = run_unverified("local t = {}; local a = [1];", |c| {
		let append = first(c, Op::AppendArray);
		let table = c.get(first(c, Op::NewObj)).unwrap().arg0;
		c.get_mut(append).unwrap().arg0 = table;
	})
	.unwrap_err();
	assert!(err.contains("append to a table, not an array"), "{err}");
	let err = run_unverified("local x = 1; local y = 2;", |c| {
		let i = first(c, Op::LoadInt);
		let x = c.get(i).unwrap().arg0;
		let next = c.id(i + 2).unwrap();
		c.insert_after(i, vec![Instr { jump: Some(next), ..Instr::new(Op::PostForeach, x, 0, 0, 0) }]).unwrap();
	})
	.unwrap_err();
	assert!(err.contains("where a generator was"), "{err}");
	let err = run_unverified("local x = 1;", |c| c.insert_before(0, vec![Instr::new(Op::Yield, 0xFF, 0xFF, 0, 0)]).map(|_| ()).unwrap()).unwrap_err();
	assert!(err.contains("outside a generator"), "{err}");
}

#[test]
fn a_closure_with_outer_values_writes_whole_kinds() {
	// The VM used to write a 4-byte enum as 8 bytes, the rest whatever was in memory.
	let main = main_of("local a = 1; local f = function () { return a; };");
	assert!(all_functions(&main).iter().flat_map(|f| &f.outer_values).all(|o| o.kind <= 1));
}

#[test]
fn the_verifier_never_panics_on_mutants() {
	let main = main_of(RICH);
	let functions = all_functions(&main);
	let mut state = 0x1234_5678_u64;
	let mut next = move || {
		state ^= state << 13;
		state ^= state >> 7;
		state ^= state << 17;
		state
	};
	for _ in 0..20_000 {
		let mut f = functions[(next() % functions.len() as u64) as usize].clone();
		let n = f.instructions.len() as u64;
		let i = (next() % n) as usize;
		let v = next();
		match v % 6 {
			0 => f.instructions[i].op = (v >> 8) as u8 % 0x40,
			1 => f.instructions[i].arg0 = (v >> 8) as u8,
			2 => f.instructions[i].arg1 = (v >> 8) as i32 % 300,
			3 => f.instructions[i].arg2 = (v >> 8) as u8,
			4 => f.instructions[i].arg3 = (v >> 8) as u8,
			_ => f.stack_size = (v >> 8) as i64 % 300 - 20,
		}
		let _ = verify(&f);
	}
}

#[test]
fn a_function_literal_can_be_a_closure_set_after_loading() {
	// What a transpiler's call into a mod's function compiles to: the function as a literal.
	let vm = SQVM::new(1024);
	let mut main = decode(&compiled(&vm, "function f() { return 1; } return f();")).unwrap();
	let mut code = Code::decode(&main.functions[0]).unwrap();
	let slot = code.literals.len();
	code.literals.push(Constant::Null);
	let ret = first(&code, Op::Return);
	let (tmp, this, out) = (code.alloc_temp().unwrap(), code.alloc_temp().unwrap(), code.get(ret).unwrap().arg1 as u8);
	code.insert_before(ret, vec![
		Instr::new(Op::Load, tmp, slot as i32, 0, 0),
		Instr::new(Op::LoadRoot, this, 0, 0, 0),
		Instr::new(Op::Call, out, i32::from(tmp), this, 1),
	]).unwrap();
	main.functions[0] = code.encode().unwrap();
	verify(&main.functions[0]).unwrap();
	let closure = vm.load_closure(&encode(&main)).unwrap();
	let hook = vm.compile("return 41 + 1;", "hook").unwrap();
	closure.set_function_literal(&vm, &[0], slot, &hook).unwrap();
	assert_eq!(closure.call_ret::<i64, _>(&vm, ()).unwrap(), Some(42));
	assert!(closure.set_function_literal(&vm, &[5], 0, &hook).unwrap_err().contains("no such nested function"));
	assert!(closure.set_function_literal(&vm, &[0], 99, &hook).unwrap_err().contains("no such literal"));
}

/// `source`'s nested function `name`, its `Call` made a `TailCall`: what a transpiler
/// could write, and the compiler never does inside a `try` (it pops the trap first).
fn tail_call_under_a_trap(source: &str, name: &str) -> (FunctionProto, usize) {
	let mut main = main_of(source);
	let at = main.functions.iter().position(|f| f.name_text().as_deref() == Some(name)).expect("the function");
	let mut code = Code::decode(&main.functions[at]).unwrap();
	let call = first(&code, Op::Call);
	code.get_mut(call).unwrap().op = Op::TailCall;
	main.functions[at] = code.encode().unwrap();
	(main, at)
}

const TAIL_CALL_IN_TRY: &str = r#"
	function callee() { local a = "x", b = "the callee's literal"; throw "boom"; }
	function caller() { try { return callee(); } catch (e) { return "the handler's literal"; } }
	return caller();
"#;

/// A tail call reuses its frame, exception traps and all: the callee's error would run
/// the caller's handler against the callee's literals, functions and outer values.
#[test]
fn the_verifier_rejects_a_tail_call_with_a_trap_pushed() {
	let (main, at) = tail_call_under_a_trap(TAIL_CALL_IN_TRY, "caller");
	let err = verify(&main.functions[at]).expect_err("a tail call inside a try");
	assert!(err.message.contains("tail call") && err.message.contains("trap"), "{err}");
	// A tail call with none pushed is what the compiler makes.
	let plain = main_of("function f() { return 1; } function g() { return f(); } return g();");
	assert!(plain.functions[1].instructions.iter().any(|r| r.op == Op::TailCall as u8));
	verify(&plain.functions[1]).expect("a tail call outside a try");
}

/// The VM itself gives such code a plain call, so the handler runs in its own function.
#[test]
fn the_vm_runs_a_tail_call_with_a_trap_pushed_as_a_call() {
	let (main, _) = tail_call_under_a_trap(TAIL_CALL_IN_TRY, "caller");
	let vm = SQVM::new(1024);
	// SAFETY: the VM makes the one thing the verifier rejects here a plain call.
	let result = unsafe { vm.load_closure_unchecked(&encode(&main)) }.unwrap().call_ret::<String, _>(&vm, ()).unwrap();
	assert_eq!(result.as_deref(), Some("the handler's literal"));
}

/// Debug information the VM reads without a check when it reports an error or a script
/// asks for `getstackinfos`: a local's register, and the names as strings.
#[test]
fn the_verifier_rejects_debug_information_the_vm_cant_read() {
	const SOURCE: &str = "local a = 1; local f = function() { return a; }; return f();";
	let reject = |edit: &dyn Fn(&mut FunctionProto), why: &str| {
		let mut main = main_of(SOURCE);
		edit(&mut main);
		let err = verify(&main).expect_err(why);
		assert!(err.message.contains(why), "{why}: {err}");
	};
	// A register past the frame, also when it only looks negative as a signed number.
	reject(&|p| p.locals[0].pos = p.stack_size as u64, "outside the stack");
	reject(&|p| p.locals[0].pos = 1 << 63, "outside the stack");
	reject(&|p| p.locals[0].pos = u64::MAX, "outside the stack");
	// Names that aren't strings: the VM hands their bytes out as C strings.
	reject(&|p| p.locals[0].name = Constant::Integer(0x4141_4141), "isn't a string");
	reject(&|p| p.locals[0].name = Constant::Null, "isn't a string");
	reject(&|p| p.functions[0].outer_values[0].name = Constant::Integer(7), "isn't a string");
	// No parameters at all (every function has `this`): with `...` the VM writes the
	// arguments' array below the frame.
	reject(&|p| p.parameters.clear(), "no parameters");

	// A function's own outer values, checked when it is the one verified.
	let mut main = main_of(SOURCE);
	main.functions[0].outer_values[0].name = Constant::Float(1.0);
	let err = verify(&main.functions[0]).expect_err("its own outer value");
	assert!(err.message.contains("isn't a string"), "{err}");
}

/// Loading is checked: code that would read outside its function's tables doesn't load.
#[test]
fn a_stream_that_fails_the_verifier_does_not_load() {
	let vm = SQVM::new(1024);
	let mut code = Code::decode(&main_of("local a = \"x\"; return a;")).unwrap();
	let load = first(&code, Op::Load);
	code.get_mut(load).unwrap().arg1 = 1_000_000;
	let bytes = encode(&code.encode().unwrap());
	let err = vm.load_closure(&bytes).err().expect("a literal a million past the table");
	assert!(err.contains("a literal outside the table"), "{err}");
	// In a nested function too, and a stream that isn't one.
	let mut main = main_of("function f() { local a = \"x\"; return a; } return f();");
	let mut code = Code::decode(&main.functions[0]).unwrap();
	let load = first(&code, Op::Load);
	code.get_mut(load).unwrap().arg1 = 1_000_000;
	main.functions[0] = code.encode().unwrap();
	let err = vm.load_closure(&encode(&main)).err().expect("the nested function is checked");
	assert!(err.contains("a literal outside the table") && err.contains("f"), "{err}");
	assert!(vm.load_closure(b"not a closure stream").is_err());
	// What the compiler made loads and runs.
	let good = vm.load_closure(&compiled(&vm, "return 6 * 7;")).unwrap();
	assert_eq!(good.call_ret::<i64, _>(&vm, ()).unwrap(), Some(42));
}

/// A stream's root has no function around it to take outer values from: the VM makes
/// its closure with every outer null, so a root that reads one doesn't load. Nor does
/// a nested function that copies an outer of the root.
#[test]
fn a_root_with_outer_values_does_not_load() {
	let vm = SQVM::new(1024);
	let mut main = main_of("return 1;");
	main.outer_values.push(proto::OuterValue { kind: 0, src: Constant::Integer(0), name: Constant::string("x") });
	let mut code = Code::decode(&main).unwrap();
	let ret = first(&code, Op::Return);
	code.insert_before(ret, vec![Instr::new(Op::GetOuter, 0, 0, 0, 0)]).unwrap();
	let main = code.encode().unwrap();
	// Its own code is fine: it is the root that can't have outer values.
	verify(&main).unwrap();
	let err = verify_tree(&main).expect_err("a root with an outer value");
	assert!(err.message.contains("root") && err.message.contains("outer"), "{err}");
	let err = vm.load_closure(&encode(&main)).err().expect("a root with an outer value doesn't load");
	assert!(err.contains("outer"), "{err}");

	// A nested function's outer copied from the root's own (kind 1): there is none.
	let mut main = main_of("local a = 1; local f = function() { return a; }; return f();");
	main.functions[0].outer_values[0].kind = 1;
	main.functions[0].outer_values[0].src = Constant::Integer(0);
	let err = vm.load_closure(&encode(&main)).err().expect("a nested outer copied from a root's");
	assert!(err.contains("outer value \"a\" reads 0, outside 0"), "{err}");
}
