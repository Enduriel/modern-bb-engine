//! [`SqStrongRef::plain_data_problem`]: whether a value is plain data, what JSON can hold:
//! null, numbers, bools and strings, in tables (with string keys) and arrays, nested to
//! any depth, without cycles. For natives that hand a value on as data (the UI bridge). A
//! table's entry holding any other value is no problem: it is left out, as the original's
//! UI leaves it. A weak reference held in a container reads as what it refers to, as a
//! script reading it gets.
//!
//! It reads types only, in place on the stack (no copies of strings or containers), and
//! builds the path to a bad value only on the way out of a failure. Each level of nesting
//! takes three stack slots, reserved as it goes, so data nested deeper than a native's
//! frame has room for is checked too.

use crate::{SQ_OK, SQVM, SqObjectType, SqStrongRef};

impl SqStrongRef {
	/// `None` if the value is plain data (see [the module docs](self)); otherwise where
	/// and what the first value that isn't is, the path starting at `root`:
	/// `data.items[3].icon is a function`.
	pub fn plain_data_problem(&self, vm: &SQVM, root: &str) -> Option<String> {
		let ptr = vm.as_ptr();
		if let Err(e) = vm.reserve_stack(1) {
			return Some(format!("{root} can't be checked: {e}"));
		}
		self.push(vm);
		let idx = unsafe { squirrel_sys::sq_gettop(ptr) };
		let mut containers = Vec::new();
		let result = walk(vm, idx, &mut containers);
		unsafe { squirrel_sys::sq_pop(ptr, 1) };
		result.err().map(|problem| {
			let path: String = problem.path.iter().rev().map(String::as_str).collect();
			format!("{root}{path} {}", problem.what)
		})
	}
}

/// A value that isn't plain data: what it is, and the path to it, innermost first.
struct Problem {
	path: Vec<String>,
	what: String,
}

/// What a value of type `kind` is, for the message.
fn a(kind: SqObjectType) -> &'static str {
	match kind {
		SqObjectType::Closure | SqObjectType::NativeClosure => "a function",
		SqObjectType::Instance => "an instance",
		SqObjectType::Class => "a class",
		SqObjectType::WeakRef => "a weak reference",
		SqObjectType::Generator => "a generator",
		SqObjectType::Thread => "a thread",
		SqObjectType::UserData | SqObjectType::UserPointer => "userdata",
		_ => "not plain data",
	}
}

/// Whether a value of type `kind` reaches the UI.
fn crosses(kind: SqObjectType) -> bool {
	matches!(
		kind,
		SqObjectType::Null
			| SqObjectType::Integer
			| SqObjectType::Float
			| SqObjectType::Bool
			| SqObjectType::String
			| SqObjectType::Table
			| SqObjectType::Array
	)
}

/// Check the value at absolute stack index `idx`; `containers` holds the tables and
/// arrays on the way down (a cycle comes back to one of them).
fn walk(vm: &SQVM, idx: i64, containers: &mut Vec<usize>) -> Result<(), Problem> {
	let ptr = vm.as_ptr();
	let kind = vm.get_type(idx);
	let (is_table, is_array) = match kind {
		SqObjectType::Null | SqObjectType::Integer | SqObjectType::Float | SqObjectType::Bool | SqObjectType::String => {
			return Ok(());
		}
		SqObjectType::Table => (true, false),
		SqObjectType::Array => (false, true),
		other => return Err(Problem { path: Vec::new(), what: format!("is {}", a(other)) }),
	};
	debug_assert!(is_table || is_array);
	let mut raw = std::mem::MaybeUninit::<squirrel_sys::HSQOBJECT>::uninit();
	// SAFETY: a valid stack index; on success the object is initialised, and a table's or
	// array's union member is its pointer.
	let address = unsafe {
		squirrel_sys::sq_getstackobj(ptr, idx, raw.as_mut_ptr());
		raw.assume_init()._unVal.pTable as usize
	};
	if containers.contains(&address) {
		return Err(Problem { path: Vec::new(), what: "contains itself".to_string() });
	}
	// Each level holds an iterator, a key and a value on the stack.
	if let Err(e) = vm.reserve_stack(3) {
		return Err(Problem { path: Vec::new(), what: format!("can't be checked: {e}") });
	}
	containers.push(address);
	let mut result = Ok(());
	unsafe {
		squirrel_sys::sq_pushnull(ptr); // [.., container, iterator]
		while squirrel_sys::sq_next(ptr, idx) == SQ_OK {
			// [.., container, iterator, key, value]
			let top = squirrel_sys::sq_gettop(ptr);
			let segment = || {
				if is_array {
					format!("[{}]", vm.get_integer(top - 1).unwrap_or(-1))
				} else {
					format!(".{}", String::from_utf8_lossy(vm.get_bytes_ref(top - 1).unwrap_or_default()))
				}
			};
			if is_table && vm.get_type(top - 1) != SqObjectType::String {
				let key_kind = format!("{:?}", vm.get_type(top - 1)).to_lowercase();
				result = Err(Problem { path: Vec::new(), what: format!("has a {key_kind} key (only string keys reach the UI)") });
			} else if is_table && !crosses(vm.get_type(top)) {
				// Left out, as the original's UI leaves it.
			} else if let Err(mut problem) = walk(vm, top, containers) {
				problem.path.push(segment());
				result = Err(problem);
			}
			squirrel_sys::sq_pop(ptr, 2); // value, key
			if result.is_err() {
				break;
			}
		}
		squirrel_sys::sq_pop(ptr, 1); // iterator
	}
	containers.pop();
	result
}

#[cfg(test)]
mod tests {
	use crate::{Retained, SQVM, SqStrongRef, SqTable};

	fn problem(script: &str) -> Option<String> {
		let vm = SQVM::new(1024);
		vm.run_script(&format!("::__v <- {script};"), "t").unwrap();
		let value = SqTable::root(&vm).get::<SqStrongRef>("__v").expect("__v");
		value.plain_data_problem(&vm, "data")
	}

	#[test]
	fn plain_data_is_json_shaped() {
		assert_eq!(problem("null"), None);
		assert_eq!(problem("[1, 2.5, \"a\", true, null, { x = [ { y = 1 } ] }]"), None);
		assert_eq!(problem("{ a = { b = [1, 2, { c = \"d\" }] } }"), None);
		// The same table twice (not a cycle) is fine.
		assert_eq!(problem("(function() { local t = { x = 1 }; return [t, t]; })()"), None);

		assert_eq!(problem("function() {}").as_deref(), Some("data is a function"));
		assert_eq!(problem("[0, 1, 2, { icon = [function() {}] }]").as_deref(), Some("data[3].icon[0] is a function"));
		assert_eq!(problem("[class {}]").as_deref(), Some("data[0] is a class"));
		// A table's entry holding a value the UI can't is left out (Reforged's perk trees hold a function).
		assert_eq!(problem("{ items = [0, 1, 2, { icon = function() {} }], t = (class {})(), c = class {} }"), None);
		// A weak reference held in a table reads as what it refers to (as a script reading
		// it gets): the table, or null once that is gone (the original sends the table too).
		assert_eq!(problem("(function() { ::__keep <- { x = 1 }; return { w = ::__keep.weakref(), gone = {}.weakref() }; })()"), None);
		assert_eq!(problem("(function() { ::__f <- function() {}; return [::__f.weakref()]; })()").as_deref(), Some("data[0] is a function"));
		assert_eq!(problem("{ x = { [1] = 2 } }").as_deref(), Some("data.x has a integer key (only string keys reach the UI)"));
		assert_eq!(
			problem("(function() { local t = { a = [] }; t.a.push(t); return t; })()").as_deref(),
			Some("data.a[0] contains itself")
		);
	}

	/// Each level takes three stack slots, far more than a native's frame is sure of: the
	/// check reserves them as it goes (a push past the stack's end isn't checked).
	#[test]
	fn deeply_nested_data_passed_to_a_native() {
		let mut vm = SQVM::new(64);
		let seen: std::rc::Rc<std::cell::RefCell<Vec<Option<String>>>> = Default::default();
		let sink = seen.clone();
		let check = vm.make_closure(move |vm: &SQVM, v: Retained| sink.borrow_mut().push(v.0.plain_data_problem(vm, "data")));
		SqTable::root(&vm).set("check", check);
		vm.run_script(
			"local deep = 1, bad = function() {};
			for (local i = 0; i < 100; i++) { deep = (i % 2 == 0) ? [deep] : { x = deep }; bad = (i % 2 == 0) ? [bad] : { x = bad }; }
			check(deep); check(bad);",
			"t",
		)
		.unwrap();
		let seen = seen.take();
		assert_eq!(seen[0], None);
		let bad = seen[1].as_deref().expect("the function is found");
		assert!(bad.starts_with("data.x[0].x[0]") && bad.ends_with("[0] is a function"), "{bad}");
		assert_eq!(bad.matches(".x").count(), 50, "{bad}");
	}

	/// Making room can move the stack, and with it the locals that closures of the
	/// calling function captured (its open outer values): they must be found again.
	#[test]
	fn making_room_keeps_the_callers_captured_locals() {
		let mut vm = SQVM::new(64);
		let check = vm.make_closure(move |vm: &SQVM, v: Retained| v.0.plain_data_problem(vm, "data").is_none());
		SqTable::root(&vm).set("check", check);
		vm.run_script(
			"local n = 0;
			local bump = function() { n++; return n; };
			local deep = 1;
			for (local i = 0; i < 200; i++) deep = [deep];
			assert(check(deep));
			assert(bump() == 1 && bump() == 2);
			assert(n == 2);
			n = 10;
			assert(bump() == 11);",
			"t",
		)
		.expect("the captured local is still the function's own");
	}
}
