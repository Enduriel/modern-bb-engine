//! The `_code` object a transpiler gets, and the matchers it makes: one function's
//! code, changed through their methods (`docs/modding.md`, "Transpiler hooks"). Once
//! the transpiler returns, both are spent and every method throws.
//!
//! Every lookup that finds nothing throws, naming what it looked for: a game update
//! can change the code a transpiler expects, and a silent no-op would hide that. To
//! ask instead (`has`, `tryFind`) and leave the function alone when the code isn't
//! what the transpiler was written for, a transpiler calls `_code.skip(reason)`.

use std::cell::RefCell;
use std::rc::Rc;

use squirrel::bytecode::{Code, InstrId, Op, disasm};
use squirrel::{ClassBuilder, Retained, SQVM, SqArray, SqClass, SqRef, SqStrongRef, SqTable, Variadic};

use super::edit::Edit;

/// An [`Edit`], shared by a `_code` object and its matchers; `None` once spent.
type Shared = Rc<RefCell<Option<Edit>>>;

/// The payload of a `_code` object.
pub(crate) struct CodeObject {
	edit: Shared,
	script: String,
	function: String,
}

/// The payload of a matcher (`_code.matcher()`): a position in the code.
///
/// It holds instructions, not their numbers: the transpiler can insert and remove
/// instructions through `_code` while it holds the matcher, and the matcher stays on
/// the instruction it found, or says that one is gone.
pub(crate) struct Matcher {
	edit: Shared,
	/// The instruction found last.
	found: Found,
	/// Where the next `find` starts.
	next: Next,
	/// The `literal` of the last `find`'s filter: which literal `setLiteral` replaces
	/// in an instruction that reads two (`DLoad`).
	literal: Option<SqStrongRef>,
	label: String,
}

/// What a matcher is on.
#[derive(Clone, Copy)]
enum Found {
	/// Nothing yet: no `find` has.
	Nothing,
	Instr(InstrId),
	/// The matcher removed what it found.
	Removed,
}

/// Where a matcher's next `find` starts.
#[derive(Clone, Copy)]
enum Next {
	Start,
	After(InstrId),
}

/// The `_code` class (its `matcher` method makes the matchers). Neither class is a
/// global: scripts only get instances.
#[derive(Clone)]
pub(crate) struct Classes {
	code: SqClass<CodeObject>,
}

impl CodeObject {
	fn label(&self) -> String {
		format!("\"{}\" in \"{}\"", self.function, self.script)
	}
}

fn spent(label: &str) -> String {
	format!("the code of {label} was already loaded: a transpiler can only change it before it returns")
}

/// Run `f` on the edit, or fail when spent or skipped.
fn with<R>(edit: &Shared, label: &str, f: impl FnOnce(&mut Edit) -> Result<R, String>) -> Result<R, String> {
	let mut borrow = edit.borrow_mut();
	let edit = borrow.as_mut().ok_or_else(|| spent(label))?;
	if let Some(reason) = &edit.skipped {
		return Err(format!("the transpiler skipped {label} ({reason}), so it can't change it"));
	}
	f(edit)
}

/// Arguments of a method with optional ones: at most `max`, at least `min`; a
/// missing one and `null` both read as `None`.
fn optional<const MAX: usize>(args: Variadic<Retained>, name: &str, min: usize) -> Result<[Option<SqStrongRef>; MAX], String> {
	let n = args.0.len();
	if n < min || n > MAX {
		return Err(format!("{name} takes {min} to {MAX} arguments, not {n}"));
	}
	let mut given = args.0.into_iter();
	Ok(std::array::from_fn(|_| given.next().map(|a| a.0)))
}

/// An optional argument as a value, `None` for null.
fn value<'a>(vm: &'a SQVM, arg: &Option<SqStrongRef>) -> Option<SqRef<'a>> {
	arg.as_ref().and_then(|a| a.get_value::<SqRef>(vm)).filter(|v| !matches!(v, SqRef::Null))
}

fn int(vm: &SQVM, arg: &Option<SqStrongRef>, what: &str) -> Result<Option<i64>, String> {
	match value(vm, arg) {
		None => Ok(None),
		Some(SqRef::Integer(i)) => Ok(Some(i)),
		Some(other) => Err(format!("{what} is an integer, not {}", super::edit::ref_text(&other))),
	}
}

/// A filter argument: a table, or `None`.
fn filter_of(vm: &SQVM, arg: Option<SqStrongRef>) -> Result<Option<Retained>, String> {
	match value(vm, &arg) {
		None => Ok(None),
		Some(SqRef::Table(_)) => Ok(arg.map(Retained)),
		Some(other) => Err(format!("a filter is a table, not {}", super::edit::ref_text(&other))),
	}
}

/// `op` as a script gives it: a `ModernEngine.Transpiler.Op` value, a name, or null for any.
fn op_of(op: Option<SqRef>) -> Result<Option<Op>, String> {
	match op {
		None | Some(SqRef::Null) => Ok(None),
		Some(SqRef::Integer(v)) => u8::try_from(v).ok().and_then(Op::from_u8).map(Some).ok_or_else(|| format!("no opcode {v}")),
		Some(SqRef::String(name)) => Op::from_name(&name).map(Some).ok_or_else(|| format!("no opcode \"{name}\"")),
		Some(other) => Err(format!("an opcode is a ModernEngine.Transpiler.Op value or a name, not {other:?}")),
	}
}

fn describe(op: Option<Op>, filter: &Option<Retained>, vm: &SQVM) -> String {
	let op = op.map_or("an instruction".to_string(), |o| o.name().to_string());
	let filter = filter.as_ref().and_then(|f| f.0.as_table(vm)).map(|t| {
		let parts: Vec<String> = t
			.entries()
			.iter()
			.map(|(k, v)| match k {
				SqRef::String(k) => format!("{k} = {}", super::edit::ref_text(v)),
				k => format!("{} = {}", super::edit::ref_text(k), super::edit::ref_text(v)),
			})
			.collect();
		format!(" with {{ {} }}", parts.join(", "))
	});
	format!("{op}{}", filter.unwrap_or_default())
}

/// The register a script names: a number, or a parameter or local alive at `at`.
fn register(vm: &SQVM, edit: &Edit, arg: &SqStrongRef, at: usize) -> Result<u8, String> {
	match arg.get_value::<SqRef>(vm) {
		// 255 means "none" in the VM's operands.
		Some(SqRef::Integer(r)) => u8::try_from(r).ok().filter(|&r| r != 0xFF).ok_or_else(|| format!("no register {r} (0 to 254)")),
		Some(SqRef::String(name)) => {
			edit.code.register_of(&name, at).ok_or_else(|| format!("no parameter or local \"{name}\" alive at instruction {at}"))
		}
		_ => Err("a register is a number or a local's name".to_string()),
	}
}

/// Every instruction that matches.
fn find_all(vm: &SQVM, edit: &Edit, op: Option<Op>, filter: &Option<Retained>) -> Result<Vec<usize>, String> {
	let mut out = Vec::new();
	for i in 0..edit.code.len() {
		if edit.matches(vm, i, op, filter.as_ref().map(|f| &f.0))? {
			out.push(i);
		}
	}
	Ok(out)
}

/// The first instruction from `from` on that matches.
fn find(vm: &SQVM, edit: &Edit, op: Option<Op>, filter: &Option<Retained>, from: usize) -> Result<Option<usize>, String> {
	for i in from..edit.code.len() {
		if edit.matches(vm, i, op, filter.as_ref().map(|f| &f.0))? {
			return Ok(Some(i));
		}
	}
	Ok(None)
}

impl Classes {
	/// A `_code` object over `edit`.
	pub(crate) fn code_object(&self, vm: &SQVM, edit: Edit, script: &str, function: &str) -> (SqStrongRef, Rc<RefCell<Option<Edit>>>) {
		let shared = Rc::new(RefCell::new(Some(edit)));
		let object = self.code.instantiate(vm, CodeObject { edit: shared.clone(), script: script.to_string(), function: function.to_string() });
		(object, shared)
	}
}

/// Build both classes.
pub(crate) fn build_classes(vm: &mut SQVM) -> Classes {
	let matcher = build_matcher(vm);
	const NAME: &str = "ModernEngine.Code";
	let code = ClassBuilder::<CodeObject>::new(NAME)
		.method("getScript", |c: &mut CodeObject| c.script.clone())
		.method("getFunction", |c: &mut CodeObject| c.function.clone())
		.method("len", |c: &mut CodeObject| -> Result<i64, String> { with(&c.edit, &c.label(), |e| Ok(e.code.len() as i64)) })
		.method("get", |c: &mut CodeObject, vm: &SQVM, i: i64| -> Result<SqStrongRef, String> {
			with(&c.edit, &c.label(), |e| {
				let i = e.check_index(i)?;
				e.instr_table(vm, i)
			})
		})
		.method("set", |c: &mut CodeObject, vm: &SQVM, i: i64, table: Retained| -> Result<(), String> {
			with(&c.edit, &c.label(), |e| {
				let i = e.check_index(i)?;
				let base = e.code.get(i).cloned();
				let instr = e.instr_from_table(vm, &table.0, i, base.as_ref())?;
				*e.code.get_mut(i).expect("checked") = instr;
				Ok(())
			})
		})
		.method("find", |c: &mut CodeObject, vm: &SQVM, args: Variadic<Retained>| -> Result<i64, String> {
			let [op, filter, from] = optional::<3>(args, "find(op, filter = null, from = 0)", 1)?;
			let op = op_of(value(vm, &op))?;
			let filter = filter_of(vm, filter)?;
			let from = int(vm, &from, "from")?;
			let label = c.label();
			with(&c.edit, &label, |e| {
				let from = from.unwrap_or(0).max(0) as usize;
				let place = if from == 0 { "from its start".to_string() } else { format!("from instruction {from}") };
				find(vm, e, op, &filter, from)?
					.map(|i| i as i64)
					.ok_or_else(|| format!("no {} in {label} {place}", describe(op, &filter, vm)))
			})
		})
		.method("findAll", |c: &mut CodeObject, vm: &SQVM, args: Variadic<Retained>| -> Result<SqStrongRef, String> {
			let [op, filter, count] = optional::<3>(args, "findAll(op = null, filter = null, count = null)", 0)?;
			let op = op_of(value(vm, &op))?;
			let filter = filter_of(vm, filter)?;
			let count = int(vm, &count, "count")?;
			let label = c.label();
			with(&c.edit, &label, |e| {
				let found = find_all(vm, e, op, &filter)?;
				if let Some(count) = count
					&& found.len() as i64 != count
				{
					let at: Vec<String> = found.iter().map(|i| i.to_string()).collect();
					let at = if at.is_empty() { String::new() } else { format!(" (at {})", at.join(", ")) };
					return Err(format!("{count} of {} expected in {label}, found {}{at}", describe(op, &filter, vm), found.len()));
				}
				let mut out = SqArray::new(vm);
				for i in found {
					out.push(i as i64);
				}
				Ok(out.to_strong())
			})
		})
		.method("has", |c: &mut CodeObject, vm: &SQVM, args: Variadic<Retained>| -> Result<bool, String> {
			let [op, filter] = optional::<2>(args, "has(op, filter = null)", 1)?;
			let op = op_of(value(vm, &op))?;
			let filter = filter_of(vm, filter)?;
			with(&c.edit, &c.label(), |e| Ok(find(vm, e, op, &filter, 0)?.is_some()))
		})
		.method("callInfo", |c: &mut CodeObject, vm: &SQVM, i: i64| -> Result<SqStrongRef, String> {
			let label = c.label();
			with(&c.edit, &label, |e| {
				let i = e.check_index(i)?;
				let call = e.code.call(i).ok_or_else(|| {
					format!("instruction {i} of {label} isn't a call (a Call, TailCall, PrepCall or PrepCallK): `{}`", e.instruction_text(vm, i))
				})?;
				Ok(e.call_table(vm, &call))
			})
		})
		.method("lastWriteOf", |c: &mut CodeObject, vm: &SQVM, reg: Retained, before: i64| -> Result<SqStrongRef, String> {
			with(&c.edit, &c.label(), |e| {
				let before = usize::try_from(before).ok().filter(|&b| b <= e.code.len()).ok_or_else(|| e.no_instruction(before))?;
				let reg = register(vm, e, &reg.0, before.min(e.code.len().saturating_sub(1)))?;
				Ok(match e.code.last_write(reg, before) {
					Some(w) => SqStrongRef::constant(vm, squirrel::bytecode::Constant::Integer(w as i64)),
					None => SqStrongRef::constant(vm, squirrel::bytecode::Constant::Null),
				})
			})
		})
		.method("insertBefore", |c: &mut CodeObject, vm: &SQVM, i: i64, instrs: Retained| -> Result<i64, String> {
			with(&c.edit, &c.label(), |e| {
				let at = usize::try_from(i).ok().filter(|&i| i <= e.code.len()).ok_or_else(|| e.no_instruction(i))?;
				let new = e.instrs_from_array(vm, &instrs.0, at)?;
				e.code.insert_before(at, new).map_err(|err| err.0)?;
				Ok(at as i64)
			})
		})
		.method("insertAfter", |c: &mut CodeObject, vm: &SQVM, i: i64, instrs: Retained| -> Result<i64, String> {
			with(&c.edit, &c.label(), |e| {
				let at = e.check_index(i)?;
				let new = e.instrs_from_array(vm, &instrs.0, at + 1)?;
				e.code.insert_after(at, new).map_err(|err| err.0)?;
				Ok(at as i64 + 1)
			})
		})
		.method("remove", |c: &mut CodeObject, vm: &SQVM, args: Variadic<Retained>| -> Result<(), String> {
			let [i, count] = optional::<2>(args, "remove(index, count = 1)", 1)?;
			let i = int(vm, &i, "index")?.ok_or("remove needs an index")?;
			let count = int(vm, &count, "count")?;
			with(&c.edit, &c.label(), |e| {
				let at = e.check_index(i)?;
				for _ in 0..count.unwrap_or(1).max(0) {
					e.code.remove(at).map_err(|err| err.0)?;
				}
				Ok(())
			})
		})
		.method("retarget", |c: &mut CodeObject, from: i64, to: i64| -> Result<(), String> {
			with(&c.edit, &c.label(), |e| {
				let (from, to) = (e.check_index(from)?, e.check_index(to)?);
				e.code.retarget(from, to).map_err(|err| err.0)
			})
		})
		.method("allocTemp", |c: &mut CodeObject| -> Result<i64, String> {
			with(&c.edit, &c.label(), |e| e.code.alloc_temp().map(i64::from).map_err(|err| err.0))
		})
		.method("registerOf", |c: &mut CodeObject, vm: &SQVM, args: Variadic<Retained>| -> Result<i64, String> {
			let [name, at] = optional::<2>(args, "registerOf(name, at = 0)", 1)?;
			let Some(SqRef::String(name)) = value(vm, &name) else { return Err("registerOf needs a local's name".to_string()) };
			let at = int(vm, &at, "at")?;
			with(&c.edit, &c.label(), |e| {
				let at = at.unwrap_or(0).max(0) as usize;
				e.code.register_of(&name, at).map(i64::from).ok_or_else(|| format!("no parameter or local \"{name}\" alive at instruction {at}"))
			})
		})
		.method("getParams", |c: &mut CodeObject, vm: &SQVM| -> Result<SqStrongRef, String> {
			with(&c.edit, &c.label(), |e| {
				let mut out = SqArray::new(vm);
				for p in &e.code.shape().parameters {
					out.push(p.clone());
				}
				Ok(out.to_strong())
			})
		})
		.method("getLiterals", |c: &mut CodeObject, vm: &SQVM| -> Result<SqStrongRef, String> {
			with(&c.edit, &c.label(), |e| {
				let mut out = SqArray::new(vm);
				for i in 0..e.code.literals.len() {
					out.push(e.literal(vm, i));
				}
				Ok(out.to_strong())
			})
		})
		.method("getLiteral", |c: &mut CodeObject, vm: &SQVM, index: i64| -> Result<SqStrongRef, String> {
			with(&c.edit, &c.label(), |e| Ok(e.literal(vm, e.check_literal(index)?)))
		})
		.method("replaceLiteral", |c: &mut CodeObject, vm: &SQVM, old: Retained, new: Retained| -> Result<i64, String> {
			let label = c.label();
			with(&c.edit, &label, |e| {
				let i = (0..e.code.literals.len())
					.find(|&i| e.literal_is(vm, i, &old.0))
					.ok_or_else(|| format!("no literal {} in {label}", super::edit::value_text(vm, &old.0)))?;
				e.set_literal(vm, i, &new.0);
				Ok(i as i64)
			})
		})
		.method("addLiteral", |c: &mut CodeObject, vm: &SQVM, value: Retained| -> Result<i64, String> {
			with(&c.edit, &c.label(), |e| Ok(i64::from(e.add_literal(vm, &value.0))))
		})
		.method("findLiteral", |c: &mut CodeObject, vm: &SQVM, value: Retained| -> Result<i64, String> {
			let label = c.label();
			with(&c.edit, &label, |e| {
				(0..e.code.literals.len())
					.find(|&i| e.literal_is(vm, i, &value.0))
					.map(|i| i as i64)
					.ok_or_else(|| format!("no literal {} in {label}", super::edit::value_text(vm, &value.0)))
			})
		})
		.method("callHook", |c: &mut CodeObject, vm: &SQVM, args: Variadic<Retained>| -> Result<SqStrongRef, String> {
			let [function, arguments, into] = optional::<3>(args, "callHook(function, arguments = [], into = null)", 1)?;
			let function = function.filter(|f| matches!(f.get_value::<SqRef>(vm), Some(SqRef::Other(squirrel::SqObjectType::Closure | squirrel::SqObjectType::NativeClosure))));
			let function = function.ok_or("callHook calls a function: give one")?;
			let into = into.filter(|i| !matches!(i.get_value::<SqRef>(vm), Some(SqRef::Null)));
			with(&c.edit, &c.label(), |e| {
				let arguments = match arguments.as_ref().map(|a| a.as_array(vm)) {
					None => Vec::new(),
					Some(Some(array)) => array.to_vec::<SqStrongRef>(),
					Some(None) => return Err("callHook's arguments are an array".to_string()),
				};
				e.call_hook(vm, &function, &arguments, into)
			})
		})
		.method("disassemble", |c: &mut CodeObject, vm: &SQVM| -> Result<String, String> {
			with(&c.edit, &c.label(), |e| Ok(e.disassemble(vm)))
		})
		.method("skip", |c: &mut CodeObject, reason: String| -> Result<(), String> {
			with(&c.edit, &c.label(), |e| {
				e.skipped = Some(reason);
				Ok(())
			})
		})
		.method("matcher", move |c: &mut CodeObject, vm: &SQVM| -> Result<SqStrongRef, String> {
			if c.edit.borrow().is_none() {
				return Err(spent(&c.label()));
			}
			Ok(matcher.instantiate(vm, Matcher { edit: c.edit.clone(), found: Found::Nothing, next: Next::Start, literal: None, label: c.label() }))
		})
		.build(vm);
	SqTable::root(vm).remove(NAME);
	Classes { code }
}

impl Matcher {
	/// Where the instruction it found is now.
	fn at(&self) -> Result<usize, String> {
		with(&self.edit, &self.label, |e| self.at_in(e))
	}

	fn at_in(&self, e: &Edit) -> Result<usize, String> {
		let label = &self.label;
		match self.found {
			Found::Nothing => Err(format!("the matcher on {label} hasn't found anything yet: call find first")),
			Found::Removed => Err(format!("the matcher on {label} removed what it found: call find again")),
			Found::Instr(id) => e.code.index_of(id).ok_or_else(|| {
				format!("the instruction the matcher on {label} found has been removed from the code: call find again")
			}),
		}
	}

	/// Where the next find starts now.
	fn from_in(&self, e: &Edit) -> Result<usize, String> {
		match self.next {
			Next::Start => Ok(0),
			Next::After(id) => e.code.index_of(id).map(|i| i + 1).ok_or_else(|| {
				format!("the instruction the matcher on {} was after has been removed from the code: start a new matcher", self.label)
			}),
		}
	}

	/// Where the next find starts, for its error.
	fn place(&self) -> String {
		match with(&self.edit, &self.label, |e| self.from_in(e)) {
			Ok(0) => "from its start".to_string(),
			Ok(from) => format!("after instruction {}", from - 1),
			Err(_) => "on".to_string(),
		}
	}

	/// The next instruction that matches, without moving.
	fn find(&self, vm: &SQVM, op: Option<Op>, filter: &Option<Retained>) -> Result<Option<usize>, String> {
		with(&self.edit, &self.label, |e| find(vm, e, op, filter, self.from_in(e)?))
	}

	/// Move onto the instruction at `i`.
	fn land_on(&mut self, i: usize) -> Result<(), String> {
		let id = with(&self.edit, &self.label, |e| Ok(e.code.id(i).expect("an instruction of the code")))?;
		self.found = Found::Instr(id);
		self.next = Next::After(id);
		Ok(())
	}

	/// Move onto `found`, found with `filter`.
	fn land(&mut self, vm: &SQVM, found: usize, filter: &Option<Retained>) -> Result<(), String> {
		self.land_on(found)?;
		self.literal = filter.as_ref().and_then(|f| f.0.get_member::<SqStrongRef>(vm, "literal"));
		Ok(())
	}
}

fn build_matcher(vm: &mut SQVM) -> SqClass<Matcher> {
	const NAME: &str = "ModernEngine.Matcher";
	let class = ClassBuilder::<Matcher>::new(NAME)
		.method("find", |m: &mut Matcher, vm: &SQVM, args: Variadic<Retained>| -> Result<SqStrongRef, String> {
			let [op, filter] = optional::<2>(args, "find(op, filter = null)", 1)?;
			let (op, filter) = (op_of(value(vm, &op))?, filter_of(vm, filter)?);
			let place = m.place();
			let found = m.find(vm, op, &filter)?.ok_or_else(|| format!("no {} in {} {place}", describe(op, &filter, vm), m.label))?;
			m.land(vm, found, &filter)?;
			Ok(vm.this_ref())
		})
		.method("tryFind", |m: &mut Matcher, vm: &SQVM, args: Variadic<Retained>| -> Result<SqStrongRef, String> {
			let [op, filter] = optional::<2>(args, "tryFind(op, filter = null)", 1)?;
			let (op, filter) = (op_of(value(vm, &op))?, filter_of(vm, filter)?);
			Ok(match m.find(vm, op, &filter)? {
				Some(found) => {
					m.land(vm, found, &filter)?;
					vm.this_ref()
				}
				None => SqStrongRef::constant(vm, squirrel::bytecode::Constant::Null),
			})
		})
		.method("findCall", |m: &mut Matcher, vm: &SQVM, name: String| -> Result<SqStrongRef, String> {
			let place = m.place();
			let label = m.label.clone();
			let found = with(&m.edit, &label, |e| {
				let from = m.from_in(e)?;
				Ok((from..e.code.len()).find(|&i| matches!(e.code.get(i).map(|c| c.op), Some(Op::Call | Op::TailCall)) && e.callee_name(i).as_deref() == Some(name.as_str())))
			})?;
			let found = found.ok_or_else(|| format!("no call of \"{name}\" in {label} {place}"))?;
			m.land(vm, found, &None)?;
			Ok(vm.this_ref())
		})
		.method("renameCall", |m: &mut Matcher, vm: &SQVM, name: String| -> Result<SqStrongRef, String> {
			let i = m.at()?;
			with(&m.edit, &m.label.clone(), |e| e.rename_call(vm, i, &name))?;
			Ok(vm.this_ref())
		})
		.method("pos", |m: &mut Matcher| -> Result<i64, String> { m.at().map(|i| i as i64) })
		.method("get", |m: &mut Matcher, vm: &SQVM| -> Result<SqStrongRef, String> {
			let i = m.at()?;
			with(&m.edit, &m.label.clone(), |e| e.instr_table(vm, i))
		})
		.method("set", |m: &mut Matcher, vm: &SQVM, table: Retained| -> Result<SqStrongRef, String> {
			let i = m.at()?;
			with(&m.edit, &m.label.clone(), |e| {
				let base = e.code.get(i).cloned();
				let instr = e.instr_from_table(vm, &table.0, i, base.as_ref())?;
				*e.code.get_mut(i).expect("found") = instr;
				Ok(())
			})?;
			Ok(vm.this_ref())
		})
		.method("setLiteral", |m: &mut Matcher, vm: &SQVM, value: Retained| -> Result<SqStrongRef, String> {
			let i = m.at()?;
			let label = m.label.clone();
			let wanted = m.literal.clone();
			with(&m.edit, &label, |e| {
				let operands = e.literal_operands(i);
				// The one the find's `literal` matched, else the only one.
				let picked: Vec<_> = match &wanted {
					Some(want) => operands.iter().filter(|&&(_, lit)| e.literal_is(vm, lit, want)).collect(),
					None => operands.iter().collect(),
				};
				let [&(w, _)] = picked[..] else {
					return Err(format!(
						"instruction {i} of {label} reads {} literals; find it with a `literal` filter to say which setLiteral replaces",
						operands.len()
					));
				};
				// A literal of its own: other instructions reading the old one keep it.
				let new = e.add_literal(vm, &value.0);
				let instr = e.code.get_mut(i).expect("found");
				match w {
					1 => instr.arg1 = new,
					_ => {
						instr.arg3 = u8::try_from(new).map_err(|_| "the literal table is past 255, which DLoad's second literal can't reach".to_string())?;
					}
				}
				Ok(())
			})?;
			Ok(vm.this_ref())
		})
		.method("insertBefore", |m: &mut Matcher, vm: &SQVM, args: Variadic<Retained>| -> Result<SqStrongRef, String> {
			let [instrs, take_jumps] = optional::<2>(args, "insertBefore(instructions, takeJumps = false)", 1)?;
			let instrs = Retained(instrs.ok_or("insertBefore needs instructions")?);
			let take_jumps = match value(vm, &take_jumps) {
				None => None,
				Some(SqRef::Bool(b)) => Some(b),
				Some(other) => return Err(format!("takeJumps is a bool, not {}", super::edit::ref_text(&other))),
			};
			let i = m.at()?;
			// It stays on the instruction it found, now after the inserted code.
			with(&m.edit, &m.label.clone(), |e| {
				let new = e.instrs_from_array(vm, &instrs.0, i)?;
				let n = new.len();
				e.code.insert_before(i, new).map_err(|err| err.0)?;
				if take_jumps.unwrap_or(false) && n > 0 {
					e.code.retarget(i + n, i).map_err(|err| err.0)?;
				}
				Ok(())
			})?;
			Ok(vm.this_ref())
		})
		.method("insertAfter", |m: &mut Matcher, vm: &SQVM, instrs: Retained| -> Result<SqStrongRef, String> {
			let i = m.at()?;
			let n = with(&m.edit, &m.label.clone(), |e| {
				let new = e.instrs_from_array(vm, &instrs.0, i + 1)?;
				let n = new.len();
				e.code.insert_after(i, new).map_err(|err| err.0)?;
				Ok(n)
			})?;
			// The next find starts after the inserted code.
			if n > 0 {
				m.next = Next::After(with(&m.edit, &m.label.clone(), |e| Ok(e.code.id(i + n).expect("inserted")))?);
			}
			Ok(vm.this_ref())
		})
		.method("remove", |m: &mut Matcher, vm: &SQVM| -> Result<SqStrongRef, String> {
			let i = m.at()?;
			let before = with(&m.edit, &m.label.clone(), |e| {
				e.code.remove(i).map_err(|err| err.0)?;
				Ok(i.checked_sub(1).and_then(|p| e.code.id(p)))
			})?;
			// Nothing is found now; the next find starts where it was.
			m.found = Found::Removed;
			m.next = before.map_or(Next::Start, Next::After);
			Ok(vm.this_ref())
		})
		.build(vm);
	SqTable::root(vm).remove(NAME);
	class
}

/// The disassembly of `code`, for `Transpiler.disassemble`.
pub(crate) fn disassemble(code: &Code) -> String {
	disasm::disassemble(code)
}
