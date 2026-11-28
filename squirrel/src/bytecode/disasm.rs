//! A function's code as text, for mod authors writing transpilers
//! (`ModernEngine.Transpiler.disassemble`).

use std::fmt::Write;

use super::operands::{Arg, BITWISE_OPS, CMP_OPS, args};
use super::{Code, Instr};

/// How literal `index` reads, when the caller knows better than the literal table
/// (a function put there after loading, which the table holds as `null`).
type LiteralText<'a> = &'a dyn Fn(usize) -> Option<String>;

/// One operand as text.
fn operand(code: &Code, instr: &Instr, i: usize, which: usize, literal: LiteralText) -> Option<String> {
	let raw = match which {
		0 => i64::from(instr.arg0),
		1 => i64::from(instr.arg1),
		2 => i64::from(instr.arg2),
		_ => i64::from(instr.arg3),
	};
	let shape = code.shape();
	Some(match args(instr)[which] {
		Arg::Unused => return None,
		Arg::Reg => format!("r{raw}"),
		Arg::RegOrNone if raw == 0xFF => "-".to_string(),
		Arg::RegOrNone => format!("r{raw}"),
		Arg::Literal => match (literal(raw as usize), code.literals.get(raw as usize)) {
			(Some(text), _) => format!("lit{raw}({text})"),
			(None, Some(value)) => format!("lit{raw}({value})"),
			(None, None) => format!("lit{raw}(missing)"),
		},
		Arg::Outer => match shape.outer_values.get(raw as usize) {
			Some(o) => format!("outer{raw}({})", o.name),
			None => format!("outer{raw}(missing)"),
		},
		Arg::Function => match shape.functions.get(raw as usize) {
			Some(f) => format!("fn{raw}({})", f.name_text().unwrap_or_else(|| "anonymous".into())),
			None => format!("fn{raw}(missing)"),
		},
		Arg::Jump => match code.jump_target(i) {
			Some(t) => format!("-> {t}"),
			None => "-> (none)".to_string(),
		},
		Arg::CmpOp => CMP_OPS.iter().find(|(v, _)| i64::from(*v) == raw).map_or(format!("cmp?{raw}"), |(_, s)| s.to_string()),
		Arg::BitwiseOp => BITWISE_OPS.iter().find(|(v, _)| i64::from(*v) == raw).map_or(format!("bitw?{raw}"), |(_, s)| s.to_string()),
		Arg::NewObjKind => ["table", "array", "class"].get(raw as usize).map_or(format!("kind?{raw}"), |s| s.to_string()),
		Arg::AppendKind => ["reg", "literal", "int", "float", "bool"].get(raw as usize).map_or(format!("kind?{raw}"), |s| s.to_string()),
		Arg::RegPair => format!("r{}:r{}", (raw as u32) >> 16, raw & 0xFFFF),
		Arg::BaseClass if raw == -1 => "-".to_string(),
		Arg::BaseClass => format!("r{raw}"),
		Arg::Flags => format!("{raw:#x}"),
		Arg::Immediate | Arg::Count | Arg::Invalid => format!("{raw}"),
	})
}

/// The instruction at `i` as one line (without its index and line number).
pub fn instruction_text(code: &Code, i: usize) -> String {
	instruction_text_with(code, i, &|_| None)
}

/// [`instruction_text`], with `literal` giving the text of literals it knows.
pub fn instruction_text_with(code: &Code, i: usize, literal: LiteralText) -> String {
	let Some(instr) = code.get(i) else { return String::new() };
	let operands: Vec<String> = (0..4).filter_map(|w| operand(code, instr, i, w, literal)).collect();
	format!("{:<12}{}", instr.op.name(), operands.join(", "))
}

/// The whole function: a header, then one line per instruction with its index and
/// the source line it reports.
pub fn disassemble(code: &Code) -> String {
	disassemble_with(code, &|_| None)
}

/// [`disassemble`], with `literal` giving the text of literals it knows.
pub fn disassemble_with(code: &Code, literal: LiteralText) -> String {
	let shape = code.shape();
	let params: Vec<String> = shape.parameters.iter().map(|p| p.as_text().unwrap_or_default().into_owned()).collect();
	let name = shape.name_text().unwrap_or_else(|| "(anonymous)".into());
	let mut out = format!("function {name}({}): {} registers, {} literals\n", params.join(", "), code.stack_size, code.literals.len());
	for i in 0..code.len() {
		let _ = writeln!(out, "{i:>5}  line {:<5} {}", code.line_of(i), instruction_text_with(code, i, literal));
	}
	out
}
