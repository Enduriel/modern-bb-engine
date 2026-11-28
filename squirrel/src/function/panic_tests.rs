//! A panic in a native function's Rust code is a Squirrel error in the script that called
//! it, not the end of the process.

use std::cell::RefCell;
use std::rc::Rc;

use crate::{ClassBuilder, ErrorValue, SQVM, SqStrongRef, SqTable};

/// Run `script`, which leaves what it caught in `::caught`.
fn caught(vm: &SQVM, script: &str) -> String {
	vm.run_script(script, "panic_test").expect("the script catches the error");
	SqTable::root(vm).get::<String>("caught").expect("::caught is a string")
}

#[test]
fn a_panic_in_a_native_is_an_error_the_script_can_catch() {
	let mut vm = SQVM::new(1024);
	vm.register("at", |i: i64| vec![10i64, 20][i as usize]);
	let top = vm.stack_top();

	let error = caught(&vm, "try { at(5); ::caught <- \"none\"; } catch (e) { ::caught <- e; }");
	assert!(error.contains("index out of bounds: the len is 2 but the index is 5"), "{error}");
	// The native is named: its closure's type and where it was registered.
	assert!(error.contains("panic_tests.rs"), "{error}");
	assert_eq!(vm.stack_top(), top, "the stack is as it was");
	assert!(!crate::in_native_call());

	// The VM and the native both still work.
	vm.run_script("assert(at(1) == 20);", "after").expect("the native runs again");
}

#[test]
fn an_uncaught_panic_is_reported_as_a_script_error() {
	let mut vm = SQVM::new(1024);
	let seen: Rc<RefCell<Vec<ErrorValue>>> = Rc::default();
	let sink = seen.clone();
	vm.set_runtime_error_handler(move |e| sink.borrow_mut().push(e.error.clone()));
	vm.register("boom", || -> i64 { panic!("the tile is gone") });

	let error = vm.run_script("function f() { return boom(); } f();", "uncaught").expect_err("the script fails");
	assert!(error.contains("the tile is gone"), "{error}");
	let seen = seen.take();
	assert_eq!(seen.len(), 1, "reported once");
	let ErrorValue::String(reported) = &seen[0] else { panic!("the error is a string: {:?}", seen[0]) };
	assert!(String::from_utf8_lossy(reported).contains("the tile is gone"));
}

#[test]
fn a_panic_under_a_script_callback_ends_at_the_native_that_panicked() {
	let mut vm = SQVM::new(1024);
	let outcome: Rc<RefCell<Option<Result<(), String>>>> = Rc::default();
	let sink = outcome.clone();
	vm.register("each", move |vm: &SQVM, callback: SqStrongRef| {
		// Values of this call still on the stack when the callback's native panics.
		let held = SqTable::new(vm);
		*sink.borrow_mut() = Some(callback.call(vm, (1i64,)));
		drop(held);
		7i64
	});
	vm.register("boom", |_n: i64| -> i64 { panic!("inner") });
	let top = vm.stack_top();

	// The outer native sees its callback fail and returns as usual.
	vm.run_script("assert(each(function(n) { boom(n); }) == 7);", "nested").expect("the outer native returns");
	let error = outcome.take().expect("the callback ran").expect_err("the callback failed");
	assert!(error.contains("inner"), "{error}");
	assert_eq!(vm.stack_top(), top);
}

struct Bag {
	items: Vec<i64>,
}

#[test]
fn a_panic_in_a_method_or_a_property_is_an_error_too() {
	let mut vm = SQVM::new(1024);
	let bag = ClassBuilder::<Bag>::new("Bag")
		.method("at", |bag: &mut Bag, i: i64| bag.items[i as usize])
		.property("First", |bag: &Bag| bag.items[0], |bag: &mut Bag, v: i64| bag.items[0] = v)
		.build(&mut vm);
	vm.register("makeBag", move |vm: &SQVM| bag.instantiate(vm, Bag { items: Vec::new() }));

	let script = |body: &str| format!("local b = makeBag(); try {{ {body}; ::caught <- \"none\"; }} catch (e) {{ ::caught <- e; }}");
	let method = caught(&vm, &script("b.at(3)"));
	assert!(method.contains("index out of bounds") && method.contains("Bag.at"), "{method}");
	// A property is read and written without a call where the VM can (the direct route).
	let read = caught(&vm, &script("local x = b.First"));
	assert!(read.contains("index out of bounds"), "{read}");
	let write = caught(&vm, &script("b.First = 1"));
	assert!(write.contains("index out of bounds"), "{write}");
}

#[test]
fn a_panic_with_a_payload_that_is_not_text_is_still_an_error() {
	let mut vm = SQVM::new(1024);
	vm.register("boom", || -> i64 { std::panic::panic_any(42i32) });
	let error = caught(&vm, "try { boom(); ::caught <- \"none\"; } catch (e) { ::caught <- e; }");
	assert!(error.contains("panicked"), "{error}");
}

/// The profiler's open calls stay matched when a native panics.
#[test]
fn a_panic_in_a_profiled_native_closes_its_call() {
	let mut vm = SQVM::new(1024);
	vm.register("boom", || -> i64 { panic!("profiled") });
	vm.register("fine", || 1i64);
	let mut profiler = crate::ScriptProfiler::new();
	vm.profiled(&mut profiler, || {
		vm.run_script("for (local i = 0; i < 3; i++) { try { boom(); } catch (e) {} fine(); }", "profiled").expect("runs");
	});
	let profile = profiler.profile();
	// Each native is its own function (its closure's type), called three times.
	let natives: Vec<u64> = profile.functions.iter().filter(|f| f.kind == crate::FunctionKind::Native).map(|f| f.calls).collect();
	assert_eq!(natives, [3, 3], "{:?}", profile.functions);
	assert_eq!(profile.unmatched, 0);
}

/// Records, when dropped, whether a panic there would have been taken for a native's.
struct Witness(Rc<RefCell<Vec<(&'static str, bool)>>>);

impl Drop for Witness {
	fn drop(&mut self) {
		self.0.borrow_mut().push(("release", crate::in_native_call()));
	}
}

/// The VM's other calls into Rust (print, compile errors, a native instance's release)
/// catch no panic: one there ends the process, so a panic hook must not take it for a
/// native's, even when a native's script runs them.
#[test]
fn a_hook_run_under_a_native_is_not_a_native_call() {
	let mut vm = SQVM::new(1024);
	let seen: Rc<RefCell<Vec<(&'static str, bool)>>> = Rc::default();
	let sink = seen.clone();
	vm.set_print_handler(move |_| sink.borrow_mut().push(("print", crate::in_native_call())));
	let sink = seen.clone();
	vm.set_compile_error_handler(move |_| sink.borrow_mut().push(("compile", crate::in_native_call())));
	let witness = ClassBuilder::<Witness>::new("Witness").build(&mut vm);
	let sink = seen.clone();
	vm.register("makeWitness", move |vm: &SQVM| witness.instantiate(vm, Witness(sink.clone())));
	vm.register("run", |vm: &SQVM, script: String| {
		assert!(crate::in_native_call());
		let _ = vm.run_script(&script, "under_native");
		crate::in_native_call()
	});

	vm.run_script(
		"assert(run(\"print(1); local w = makeWitness(); w = null;\")); assert(run(\"local = ;\"));",
		"hooks",
	)
	.expect("runs");
	assert_eq!(*seen.borrow(), [("print", false), ("release", false), ("compile", false)]);
}

/// Foreign callbacks a native's wait runs (an event loop's work) can't be unwound out of:
/// in [`crate::outside_native_call`] a panic hook sees no native call, and once the scope
/// ends, by return or unwind, the native's call counts again.
#[test]
fn outside_a_native_call_a_panic_is_not_a_natives() {
	let mut vm = SQVM::new(1024);
	let seen: Rc<RefCell<Vec<bool>>> = Rc::default();
	let sink = seen.clone();
	vm.register("wait", move || {
		let mut seen = sink.borrow_mut();
		seen.push(crate::in_native_call());
		seen.push(crate::outside_native_call(crate::in_native_call));
		seen.push(crate::in_native_call());
		let unwound = std::panic::catch_unwind(|| crate::outside_native_call(|| panic!("in a callback")));
		assert!(unwound.is_err());
		seen.push(crate::in_native_call());
		0i64
	});
	vm.run_script("wait();", "outside").expect("runs");
	assert_eq!(*seen.borrow(), [true, false, true, true]);
	assert!(!crate::in_native_call());
	assert!(!crate::outside_native_call(crate::in_native_call), "nothing open: still none");
	assert!(!crate::in_native_call());
}
