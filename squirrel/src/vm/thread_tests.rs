//! Natives called from a coroutine (`::newthread`) get the coroutine's VM handle, which
//! has no foreign pointer of its own: the VM's context is the root VM's.

use std::cell::RefCell;
use std::rc::Rc;

use crate::{SQVM, SqTable};

#[test]
fn a_compile_error_is_captured_on_a_coroutine() {
	let mut vm = SQVM::new(1024);
	let reported = Rc::new(std::cell::Cell::new(false));
	let flag = reported.clone();
	vm.set_compile_error_handler(move |_e| flag.set(true));
	vm.register("line_of_error", |vm: &SQVM, source: String| vm.compile_capturing(&source, "test").err().map_or(0, |e| e.line));
	vm.run_script(
		"::line <- ::newthread(function() { return line_of_error(\"local a = 1;\\nthis is not squirrel (\"); }).call();",
		"thread",
	)
	.expect("the coroutine runs");
	assert_eq!(SqTable::root(&vm).get::<i64>("line"), Some(2));
	assert!(!reported.get(), "the handler was called too");
}

#[test]
fn a_coroutine_prints_and_reports_through_the_handlers() {
	let mut vm = SQVM::new(1024);
	let seen: Rc<RefCell<Vec<String>>> = Rc::default();
	let (print, error, compile) = (seen.clone(), seen.clone(), seen.clone());
	vm.set_print_handler(move |s| print.borrow_mut().push(format!("print {s}")));
	vm.set_error_handler(move |s| error.borrow_mut().push(format!("error {s}")));
	vm.set_compile_error_handler(move |e| compile.borrow_mut().push(format!("compile line {}", e.line)));
	vm.register("try_compile", |vm: &SQVM, source: String| vm.compile(&source, "test").is_ok());
	vm.run_script(
		"::newthread(function() { ::print(\"a\"); ::error(\"b\"); try_compile(\"this is not squirrel (\"); }).call();",
		"thread",
	)
	.expect("the coroutine runs");
	assert_eq!(*seen.borrow(), ["print a", "error b", "compile line 1"]);
}
