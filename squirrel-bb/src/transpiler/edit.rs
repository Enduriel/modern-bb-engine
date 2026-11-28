//! What a transpiler's `_code` object edits: one function's [`Code`] and the literals
//! in it the closure stream can't hold (a mod's function, a table), and the
//! conversions between instructions and the tables scripts see.
//!
//! An instruction as a table: `{ op, a, b, c, d, target }`, `op` a
//! `ModernEngine.Transpiler.Op` value (or its name), `a`..`d` the four operands, `target` the
//! index of the instruction a jump goes to. A register operand may be given as the
//! name of a parameter or local alive where the instruction goes (`"this"`,
//! `"_targetTile"`). Read back, a table also has `line`, and `literal` when the
//! instruction reads one.

use squirrel::bytecode::operands::{Arg, args};
use squirrel::bytecode::{Call, Code, Constant, Instr, Op, disasm};
use squirrel::{SQVM, SqArray, SqRef, SqStrongRef, SqTable};

/// One function's code being changed.
pub(crate) struct Edit {
	pub(crate) code: Code,
	/// Literals that are objects, by index (the stream holds `null` there).
	pub(crate) objects: Vec<(usize, SqStrongRef)>,
	/// Why the transpiler skipped the function (`_code.skip`), once it has.
	pub(crate) skipped: Option<String>,
}

/// A value as source text would write it: `0.25`, `"Slash"`, or its type for an
/// object (`a closure`).
pub(crate) fn value_text(vm: &SQVM, value: &SqStrongRef) -> String {
	match constant_of(vm, value) {
		Some(c) => c.to_string(),
		None => match value.get_value::<SqRef>(vm) {
			Some(SqRef::Array(_)) => "an array".to_string(),
			Some(SqRef::Table(_)) => "a table".to_string(),
			Some(SqRef::Other(t)) => format!("a {t:?}").to_lowercase(),
			_ => "a value".to_string(),
		},
	}
}

/// A table entry's value as source text would write it.
pub(crate) fn ref_text(value: &SqRef) -> String {
	match value {
		SqRef::Null => "null".to_string(),
		SqRef::Integer(i) => i.to_string(),
		SqRef::Float(x) => Constant::Float(*x).to_string(),
		SqRef::Bool(b) => b.to_string(),
		SqRef::String(t) => format!("{t:?}"),
		SqRef::Bytes(b) => format!("{:?}", String::from_utf8_lossy(b)),
		SqRef::Array(_) => "an array".to_string(),
		SqRef::Table(_) => "a table".to_string(),
		SqRef::Other(t) => format!("a {t:?}").to_lowercase(),
		_ => "a value".to_string(),
	}
}

/// A literal: a constant, or an object the stream can't hold.
fn constant_of(vm: &SQVM, value: &SqStrongRef) -> Option<Constant> {
	value.get_value::<Constant>(vm)
}

/// How an object literal reads in a disassembly: `<function name>` for a function,
/// else its type.
fn object_text(vm: &SQVM, value: &SqStrongRef) -> String {
	let name = match value.get_value::<SqRef>(vm) {
		Some(SqRef::Other(squirrel::SqObjectType::Closure | squirrel::SqObjectType::NativeClosure)) => value
			.call_method_ret::<SqStrongRef, _>(vm, "getinfos", ())
			.ok()
			.flatten()
			.and_then(|infos| infos.as_table(vm).and_then(|t| t.get_owned::<String>("name"))),
		_ => return format!("<{}>", value_text(vm, value)),
	};
	match name {
		Some(name) => format!("<function {name}>"),
		None => "<function>".to_string(),
	}
}

impl Edit {
	pub(crate) fn new(code: Code, objects: Vec<(usize, SqStrongRef)>) -> Edit {
		Edit { code, objects, skipped: None }
	}

	/// The code as text, object literals by what they are.
	pub(crate) fn disassemble(&self, vm: &SQVM) -> String {
		disasm::disassemble_with(&self.code, &|i| self.object_at(i).map(|o| object_text(vm, o)))
	}

	/// Instruction `i` as text, as in [`disassemble`](Self::disassemble).
	pub(crate) fn instruction_text(&self, vm: &SQVM, i: usize) -> String {
		disasm::instruction_text_with(&self.code, i, &|l| self.object_at(l).map(|o| object_text(vm, o)))
	}

	fn object_at(&self, i: usize) -> Option<&SqStrongRef> {
		self.objects.iter().find(|(at, _)| *at == i).map(|(_, o)| o)
	}

	fn literal_count(&self) -> usize {
		self.code.literals.len()
	}

	pub(crate) fn check_literal(&self, index: i64) -> Result<usize, String> {
		let count = self.literal_count();
		usize::try_from(index)
			.ok()
			.filter(|&i| i < count)
			.ok_or_else(|| format!("no literal {index}: the function has {count} (0 to {})", count as i64 - 1))
	}

	pub(crate) fn literal(&self, vm: &SQVM, i: usize) -> SqStrongRef {
		match self.object_at(i) {
			Some(object) => object.clone(),
			None => SqStrongRef::constant(vm, self.code.literals[i].clone()),
		}
	}

	pub(crate) fn set_literal(&mut self, vm: &SQVM, i: usize, value: &SqStrongRef) {
		self.objects.retain(|(at, _)| *at != i);
		match constant_of(vm, value) {
			Some(c) => self.code.literals[i] = c,
			None => {
				self.code.literals[i] = Constant::Null;
				self.objects.push((i, value.clone()));
			}
		}
	}

	/// The index of `value` in the literal table, added if it isn't there.
	pub(crate) fn add_literal(&mut self, vm: &SQVM, value: &SqStrongRef) -> i32 {
		let found = match constant_of(vm, value) {
			Some(c) => (0..self.literal_count()).find(|&i| self.object_at(i).is_none() && self.code.literals[i] == c),
			None => self.objects.iter().find(|(_, o)| o.identity() == value.identity()).map(|(i, _)| *i),
		};
		found.unwrap_or_else(|| {
			let i = self.literal_count();
			self.code.literals.push(Constant::Null);
			self.set_literal(vm, i, value);
			i
		}) as i32
	}

	/// Whether literal `i` is `value` (equal constants, or the same object).
	pub(crate) fn literal_is(&self, vm: &SQVM, i: usize, value: &SqStrongRef) -> bool {
		match (self.object_at(i), constant_of(vm, value)) {
			(Some(object), None) => object.identity() == value.identity(),
			(None, Some(c)) => self.code.literals.get(i) == Some(&c),
			_ => false,
		}
	}

	/// The literal indices instruction `i` reads.
	pub(crate) fn literal_operands(&self, i: usize) -> Vec<(usize, usize)> {
		let Some(instr) = self.code.get(i) else { return Vec::new() };
		let raw = [i64::from(instr.arg0), i64::from(instr.arg1), i64::from(instr.arg2), i64::from(instr.arg3)];
		args(instr)
			.into_iter()
			.enumerate()
			.filter(|(_, a)| *a == Arg::Literal)
			.map(|(w, _)| (w, raw[w] as usize))
			.collect()
	}

	/// The name of the function the call at `i` calls: `i` is the `Call` (or
	/// `TailCall`), or the `PrepCallK` that looks the function up by name.
	pub(crate) fn callee_name(&self, i: usize) -> Option<String> {
		let instr = self.code.get(i)?;
		match instr.op {
			Op::PrepCallK => self.code.literals.get(instr.arg1 as usize)?.as_text().map(|t| t.into_owned()),
			Op::Call | Op::TailCall => self.code.call(i)?.name,
			_ => None,
		}
	}

	/// The call at `i` (see [`Code::call`]), as `_code.callInfo` gives it.
	pub(crate) fn call_table(&self, vm: &SQVM, call: &Call) -> SqStrongRef {
		let mut t = SqTable::new(vm);
		t.set("call", call.call as i64);
		match call.load {
			Some(load) => t.set("load", load as i64),
			None => t.set("load", SqRef::Null),
		}
		match &call.name {
			Some(name) => t.set("name", name.clone()),
			None => t.set("name", SqRef::Null),
		}
		t.set("function", i64::from(call.function));
		t.set("this", i64::from(call.this));
		let mut args = SqArray::new(vm);
		for &a in &call.args {
			args.push(i64::from(a));
		}
		t.set("args", args);
		match call.result {
			Some(r) => t.set("result", i64::from(r)),
			None => t.set("result", SqRef::Null),
		}
		t.to_strong()
	}

	/// Rename the function the call at `i` calls: the literal its `load` looks the
	/// name up by. Other instructions reading that literal keep it. A call of a
	/// function in a local has no name of its own (see [`Call::name`]), so it fails.
	pub(crate) fn rename_call(&mut self, vm: &SQVM, i: usize, name: &str) -> Result<(), String> {
		let call = self.code.call(i).ok_or_else(|| format!("instruction {i} isn't a call (a Call, TailCall, PrepCall or PrepCallK)"))?;
		let (Some(load), Some(_)) = (call.load, &call.name) else {
			if let Some(local) = self.code.local_at(call.function, call.call) {
				return Err(format!(
					"the call at instruction {} calls the function in local \"{local}\": renaming where it's looked up would change every use of the local, not just this call",
					call.call
				));
			}
			return Err(format!("the call at instruction {} doesn't look its function up by name, so there is no name to change", call.call));
		};
		let literal = self.add_literal(vm, &SqStrongRef::constant(vm, Constant::String(name.as_bytes().to_vec())));
		self.code.get_mut(load).expect("found").arg1 = literal;
		Ok(())
	}

	/// Instruction `i` as a table.
	pub(crate) fn instr_table(&self, vm: &SQVM, i: usize) -> Result<SqStrongRef, String> {
		let instr = self.code.get(i).ok_or_else(|| self.no_instruction(i as i64))?;
		let mut t = SqTable::new(vm);
		t.set("op", instr.op as u8 as i64);
		t.set("a", i64::from(instr.arg0));
		t.set("b", i64::from(instr.arg1));
		t.set("c", i64::from(instr.arg2));
		t.set("d", i64::from(instr.arg3));
		match self.code.jump_target(i) {
			Some(target) => t.set("target", target as i64),
			None => t.set("target", SqRef::Null),
		}
		t.set("line", self.code.line_of(i));
		if let Some(&(_, lit)) = self.literal_operands(i).first() {
			t.set("literal", self.literal(vm, lit));
		}
		Ok(t.to_strong())
	}

	pub(crate) fn no_instruction(&self, i: i64) -> String {
		format!("no instruction {i}: the function has {} (0 to {})", self.code.len(), self.code.len() as i64 - 1)
	}

	pub(crate) fn check_index(&self, i: i64) -> Result<usize, String> {
		usize::try_from(i).ok().filter(|&i| i < self.code.len()).ok_or_else(|| self.no_instruction(i))
	}

	/// An instruction from its table, to go at index `at` (names of locals resolve
	/// there). `base` is an instruction to start from (for `set`): keys left out keep
	/// its values.
	pub(crate) fn instr_from_table(&self, vm: &SQVM, table: &SqStrongRef, at: usize, base: Option<&Instr>) -> Result<Instr, String> {
		let t = table.as_table(vm).ok_or("an instruction is a table: { op, a, b, c, d, target }")?;
		let op = match t.get_ref("op") {
			Some(SqRef::Integer(v)) => u8::try_from(v).ok().and_then(Op::from_u8).ok_or_else(|| format!("no opcode {v}"))?,
			Some(SqRef::String(name)) => Op::from_name(&name).ok_or_else(|| format!("no opcode \"{name}\""))?,
			None | Some(SqRef::Null) => base.map(|b| b.op).ok_or("an instruction needs an op")?,
			Some(other) => return Err(format!("op is an integer (ModernEngine.Transpiler.Op) or a name, not {other:?}")),
		};
		let mut instr = Instr::new(op, 0, 0, 0, 0);
		let mut names: Vec<(usize, String)> = Vec::new();
		for (w, key) in ["a", "b", "c", "d"].into_iter().enumerate() {
			let value = match t.get_ref(key) {
				Some(SqRef::Integer(v)) => v,
				Some(SqRef::String(name)) => {
					names.push((w, name));
					0
				}
				None | Some(SqRef::Null) => base.map_or(0, |b| [i64::from(b.arg0), i64::from(b.arg1), i64::from(b.arg2), i64::from(b.arg3)][w]),
				Some(other) => return Err(format!("{key} is an integer or a local's name, not {other:?}")),
			};
			let fits = if w == 1 { i32::try_from(value).is_ok() } else { (0..=255).contains(&value) };
			if !fits {
				return Err(format!("{key} = {value} doesn't fit its operand ({})", if w == 1 { "32 bits" } else { "0 to 255" }));
			}
			match w {
				0 => instr.arg0 = value as u8,
				1 => instr.arg1 = value as i32,
				2 => instr.arg2 = value as u8,
				_ => instr.arg3 = value as u8,
			}
		}
		let kinds = args(&instr);
		for (w, name) in names {
			if !matches!(kinds[w], Arg::Reg | Arg::RegOrNone) {
				return Err(format!("{}'s {} isn't a register, so it can't be the local \"{name}\"", op.name(), ["a", "b", "c", "d"][w]));
			}
			let reg = self
				.code
				.register_of(&name, at.min(self.code.len().saturating_sub(1)))
				.ok_or_else(|| format!("no parameter or local \"{name}\" alive at instruction {at}"))?;
			match w {
				0 => instr.arg0 = reg,
				1 => instr.arg1 = i32::from(reg),
				2 => instr.arg2 = reg,
				_ => instr.arg3 = reg,
			}
		}
		instr.jump = match (op.jump_base(), t.get_ref("target")) {
			(Some(_), Some(SqRef::Integer(target))) => Some(self.code.id(self.check_index(target)?).expect("checked")),
			(Some(_), None | Some(SqRef::Null)) => match base {
				Some(b) if b.op.jump_base().is_some() => b.jump,
				_ => return Err(format!("{} jumps: give its target, an instruction's index", op.name())),
			},
			(None, None | Some(SqRef::Null)) => None,
			(None, Some(_)) => return Err(format!("{} doesn't jump, so it takes no target", op.name())),
			(Some(_), Some(other)) => return Err(format!("target is an instruction's index, not {other:?}")),
		};
		Ok(instr)
	}

	/// The instructions in `array` (each a table), to go at `at`.
	pub(crate) fn instrs_from_array(&self, vm: &SQVM, array: &SqStrongRef, at: usize) -> Result<Vec<Instr>, String> {
		let items: Vec<SqStrongRef> = match array.as_array(vm) {
			Some(a) => a.to_vec::<SqStrongRef>(),
			None if array.as_table(vm).is_some() => vec![array.clone()],
			None => return Err("give an instruction table or an array of them".to_string()),
		};
		items.iter().map(|t| self.instr_from_table(vm, t, at, None)).collect()
	}

	/// Whether instruction `i` matches `op` (any when `None`) and every key of `filter`.
	pub(crate) fn matches(&self, vm: &SQVM, i: usize, op: Option<Op>, filter: Option<&SqStrongRef>) -> Result<bool, String> {
		let Some(instr) = self.code.get(i) else { return Ok(false) };
		if op.is_some_and(|op| op != instr.op) {
			return Ok(false);
		}
		let Some(filter) = filter else { return Ok(true) };
		let t = filter.as_table(vm).ok_or("a filter is a table: { a, b, c, d, literal, callee, target }")?;
		for (key, value) in t.entries() {
			let SqRef::String(key) = key else { return Err("a filter's keys are names".to_string()) };
			let ok = match key.as_str() {
				"a" | "b" | "c" | "d" => {
					let SqRef::Integer(want) = value else { return Err(format!("filter {key} is an integer")) };
					let have = match key.as_str() {
						"a" => i64::from(instr.arg0),
						"b" => i64::from(instr.arg1),
						"c" => i64::from(instr.arg2),
						_ => i64::from(instr.arg3),
					};
					have == want
				}
				"literal" => {
					let want = t.get_owned::<SqStrongRef>("literal").expect("listed");
					self.literal_operands(i).iter().any(|&(_, lit)| self.literal_is(vm, lit, &want))
				}
				"callee" => {
					let SqRef::String(want) = value else { return Err("filter callee is a function's name".to_string()) };
					self.callee_name(i).is_some_and(|name| name == want)
				}
				"target" => {
					let SqRef::Integer(want) = value else { return Err("filter target is an instruction's index".to_string()) };
					self.code.jump_target(i) == usize::try_from(want).ok()
				}
				other => return Err(format!("no filter key \"{other}\" (a, b, c, d, literal, callee, target)")),
			};
			if !ok {
				return Ok(false);
			}
		}
		Ok(true)
	}

	/// The instructions `callHook` makes: call `function` with `this` the root table and
	/// `arguments` (each a register or a local's name), its result into `into` (a
	/// register or a local's name; dropped when `None`). New registers hold the function
	/// and the arguments, so no local is touched.
	pub(crate) fn call_hook(&mut self, vm: &SQVM, function: &SqStrongRef, arguments: &[SqStrongRef], into: Option<SqStrongRef>) -> Result<SqStrongRef, String> {
		let literal = self.add_literal(vm, function);
		let f = self.code.alloc_temp().map_err(|e| e.0)?;
		let this = self.code.alloc_temp().map_err(|e| e.0)?;
		for _ in arguments {
			self.code.alloc_temp().map_err(|e| e.0)?;
		}
		let mut out = SqArray::new(vm);
		let instr = |op: Op, a: SqRef, b: SqRef, c: i64, d: i64| {
			let mut t = SqTable::new(vm);
			t.set("op", op as u8 as i64);
			t.set("a", a);
			t.set("b", b);
			t.set("c", c);
			t.set("d", d);
			t.to_strong()
		};
		out.push(instr(Op::Load, SqRef::Integer(f.into()), SqRef::Integer(literal.into()), 0, 0));
		out.push(instr(Op::LoadRoot, SqRef::Integer(this.into()), SqRef::Integer(0), 0, 0));
		for (k, arg) in arguments.iter().enumerate() {
			let source = match arg.get_value::<SqRef>(vm) {
				Some(SqRef::Integer(r)) => SqRef::Integer(r),
				Some(SqRef::String(name)) => SqRef::String(name),
				_ => return Err(format!("argument {k} is a register or a local's name")),
			};
			out.push(instr(Op::Move, SqRef::Integer(i64::from(this) + 1 + k as i64), source, 0, 0));
		}
		let target = match into.as_ref().and_then(|i| i.get_value::<SqRef>(vm)) {
			None | Some(SqRef::Null) => SqRef::Integer(0xFF),
			Some(SqRef::Integer(r)) => SqRef::Integer(r),
			Some(SqRef::String(name)) => SqRef::String(name),
			Some(_) => return Err("into is a register or a local's name".to_string()),
		};
		out.push(instr(Op::Call, target, SqRef::Integer(f.into()), i64::from(this), 1 + arguments.len() as i64));
		Ok(out.to_strong())
	}
}
