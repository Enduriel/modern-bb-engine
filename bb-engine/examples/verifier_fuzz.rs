//! Fuzz the bytecode verifier (ROADMAP X17): mutate real functions, and check that
//! every mutant the verifier accepts runs without memory errors.
//!
//! The corpus is every function of data_001's scripts (and a few compiled snippets
//! that loop, trap and yield) that reads no outer values, so it can load on its own as
//! a script's top level. Each mutant changes one to three things (an operand to a
//! boundary value, an opcode, the stack size, an instruction removed, repeated or
//! swapped); the verifier must reject it or the mutant must run (called with nulls
//! for its parameters) to a return or a script error.
//!
//! The mutants run in a child process the parent watches: a mutant that loops forever
//! is killed and skipped; a child that dies any other way (a signal, an ASAN report)
//! fails the run, naming the mutant. For memory errors build with AddressSanitizer
//! (`squirrel-sys/build.rs`, `SQ_ASAN`), and run under a memory cap:
//!
//! ```text
//! SQ_ASAN=1 RUSTFLAGS="-Clink-arg=-L/usr/lib/gcc/x86_64-linux-gnu/15 -Clink-arg=-lasan -Cforce-frame-pointers=yes" \
//!   cargo build -p bb-engine --example verifier_fuzz
//! LD_PRELOAD=/usr/lib/gcc/x86_64-linux-gnu/15/libasan.so ASAN_OPTIONS=detect_leaks=0 \
//!   systemd-run --user --scope -p MemoryMax=4G target/debug/examples/verifier_fuzz -- --count 200000
//! ```
//!
//! Options: `--count N` mutants (default 20000), `--seed S`, `--data DIR` (default the
//! Steam install); `--show K` prints mutant K's code.

use std::io::{BufRead, BufReader, Write};
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::time::Duration;

use bb_engine::{DatArchive, transcode_cnut};
use squirrel::SQVM;
use squirrel::bytecode::{FunctionProto, decode, encode, verify};

/// A mutant that hasn't finished in this long is taken to loop forever.
const HANG: Duration = Duration::from_secs(3);

const SNIPPETS: &[&str] = &[
	r#"local t = { a = 1, b = [1, 2.5, "x"] }; local n = 0; foreach (k, v in t) { n++; }
	   try { throw "x"; } catch (e) { n += 1; }
	   function gen() { yield 1; yield 2; } foreach (x in gen()) { n += x; }
	   local f = function (_a, _b = 2) { return _a * _b; };
	   class C { x = 1; function get() { return this.x; } }
	   return n + f(3) + C().get();"#,
	r#"local s = ""; for (local i = 0; i < 10; i++) { if (i % 2 == 0 && i != 4 || i == 7) s += i; else continue; } return s;"#,
	r#"local a = [3, 1, 2]; a.sort(); local b = clone a; b.push(a.len() <=> 2); delete ::x; return typeof b + (a[0] instanceof ::Object);"#,
	r#"local x = 5; x = x << 2; x = x >>> 1 | 3 & ~x ^ 7; local t = {}; t.k <- x; t.k += 2; t.k++; return -t.k;"#,
];

struct Rng(u64);

impl Rng {
	fn next(&mut self) -> u64 {
		self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
		let mut z = self.0;
		z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
		z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
		z ^ (z >> 31)
	}
	fn below(&mut self, n: usize) -> usize {
		(self.next() % n.max(1) as u64) as usize
	}
}

/// Functions that can load as a script's top level: no outer values.
fn corpus(data: &str) -> Vec<FunctionProto> {
	let mut roots = Vec::new();
	let vm = SQVM::new(1024);
	for source in SNIPPETS {
		let closure = vm.compile(source, "snippet").expect("snippet compiles");
		roots.push(decode(&closure.write_closure(&vm).unwrap()).unwrap());
	}
	let archive_path = std::path::Path::new(data).join("data_001.dat");
	match DatArchive::open(&archive_path) {
		Ok(mut archive) => {
			for name in archive.names().into_iter().filter(|n| n.ends_with(".cnut")) {
				if let Some(bytes) = archive.read(&name).and_then(|c| transcode_cnut(&c).ok()) {
					roots.push(decode(&bytes).unwrap());
				}
			}
		}
		Err(e) => eprintln!("no vanilla scripts ({}: {e}); snippets only", archive_path.display()),
	}
	let mut out = Vec::new();
	fn walk(f: &FunctionProto, out: &mut Vec<FunctionProto>) {
		if f.outer_values.is_empty() && !f.instructions.is_empty() {
			out.push(f.clone());
		}
		f.functions.iter().for_each(|g| walk(g, out));
	}
	roots.iter().for_each(|r| walk(r, &mut out));
	out
}

/// A value for a byte or 32-bit operand: near a boundary of `f`'s tables, or random.
fn interesting(rng: &mut Rng, f: &FunctionProto) -> i64 {
	let ss = f.stack_size;
	let lits = f.literals.len() as i64;
	let picks = [0, 1, -1, 0xFE, 0xFF, ss - 1, ss, ss + 1, lits - 1, lits, f.functions.len() as i64, 2, 3, 4, 5, 6];
	if rng.below(4) == 0 { (rng.next() % 600) as i64 - 300 } else { picks[rng.below(picks.len())] }
}

/// Mutant `k`: one to three changes to one corpus function.
fn mutant(corpus: &[FunctionProto], seed: u64, k: u64) -> FunctionProto {
	let mut rng = Rng(seed ^ k.wrapping_mul(0xD6E8_FEB8_6659_FD93));
	let mut f = corpus[rng.below(corpus.len())].clone();
	for _ in 0..1 + rng.below(3) {
		let n = f.instructions.len();
		if n == 0 {
			break;
		}
		let i = rng.below(n);
		match rng.below(10) {
			0 => f.instructions[i].op = (rng.next() % 0x40) as u8,
			1 => f.instructions[i].arg0 = interesting(&mut rng, &f) as u8,
			2 | 3 => f.instructions[i].arg1 = interesting(&mut rng, &f) as i32,
			4 => f.instructions[i].arg2 = interesting(&mut rng, &f) as u8,
			5 => f.instructions[i].arg3 = interesting(&mut rng, &f) as u8,
			6 => f.stack_size = (f.stack_size + rng.below(5) as i64 - 2).max(0),
			7 => {
				f.instructions.remove(i);
			}
			8 => {
				let copy = f.instructions[i];
				f.instructions.insert(rng.below(n + 1), copy);
			}
			_ => {
				let j = rng.below(n);
				f.instructions.swap(i, j);
			}
		}
	}
	f
}

/// The child: run mutants `start..count`, printing each accepted one's number first.
fn child(corpus: &[FunctionProto], seed: u64, start: u64, count: u64) {
	let mut out = std::io::stdout().lock();
	let mut vm = SQVM::new(1024);
	vm.set_print_handler(|_| {});
	for k in start..count {
		let f = mutant(corpus, seed, k);
		if verify(&f).is_err() {
			continue;
		}
		writeln!(out, "R {k}").unwrap();
		out.flush().unwrap();
		if k % 500 == 0 {
			vm = SQVM::new(1024);
			vm.set_print_handler(|_| {});
		}
		let Ok(closure) = vm.load_closure(&encode(&f)) else {
			continue;
		};
		closure.set_f32_math(&vm, true);
		let nulls = f.parameters.len().saturating_sub(1);
		let args: Vec<squirrel::SqRef> = (0..nulls).map(|_| squirrel::SqRef::Null).collect();
		let _ = closure.call(&vm, args);
	}
	writeln!(out, "D").unwrap();
}

fn main() {
	let args: Vec<String> = std::env::args().collect();
	let opt = |name: &str| args.iter().position(|a| a == name).and_then(|i| args.get(i + 1)).cloned();
	let count: u64 = opt("--count").map_or(20_000, |v| v.parse().expect("--count N"));
	let seed: u64 = opt("--seed").map_or(0x5EED, |v| v.parse().expect("--seed S"));
	let data = opt("--data").unwrap_or_else(|| bb_engine::harness::STEAM_DATA_DIR.to_string());
	if let Some(start) = opt("--child") {
		let corpus = corpus(&data);
		child(&corpus, seed, start.parse().unwrap(), count);
		return;
	}
	let corpus = corpus(&data);
	if let Some(k) = opt("--show") {
		let f = mutant(&corpus, seed, k.parse().unwrap());
		println!("{}", squirrel::bytecode::disasm::disassemble(&squirrel::bytecode::Code::decode(&f).unwrap()));
		return;
	}
	let accepted = (0..count).filter(|&k| verify(&mutant(&corpus, seed, k)).is_ok()).count();
	println!("{} corpus functions; {count} mutants (seed {seed}), {accepted} accepted by the verifier", corpus.len());

	let exe = std::env::current_exe().unwrap();
	let (mut start, mut hung, mut ran) = (0u64, Vec::new(), 0u64);
	loop {
		let mut child = Command::new(&exe)
			.args(["--child", &start.to_string(), "--count", &count.to_string(), "--seed", &seed.to_string(), "--data", &data])
			.stdout(Stdio::piped())
			.spawn()
			.expect("start the child");
		let (tx, rx) = mpsc::channel();
		let stdout = child.stdout.take().unwrap();
		std::thread::spawn(move || {
			for line in BufReader::new(stdout).lines().map_while(Result::ok) {
				if tx.send(line).is_err() {
					break;
				}
			}
		});
		let mut last: Option<u64> = None;
		let done = loop {
			match rx.recv_timeout(HANG) {
				Ok(line) if line == "D" => break true,
				Ok(line) => {
					last = line.strip_prefix("R ").and_then(|k| k.parse().ok());
					ran += 1;
				}
				Err(mpsc::RecvTimeoutError::Timeout) => {
					let _ = child.kill();
					let _ = child.wait();
					let k = last.expect("a hang is in a mutant");
					hung.push(k);
					start = k + 1;
					break false;
				}
				Err(mpsc::RecvTimeoutError::Disconnected) => {
					let status = child.wait().unwrap();
					eprintln!("FAIL: the child died ({status}) running mutant {last:?} (seed {seed}); rerun it with --child {}", last.unwrap_or(start));
					std::process::exit(1);
				}
			}
		};
		if done {
			let status = child.wait().unwrap();
			if !status.success() {
				eprintln!("FAIL: the child exited with {status}");
				std::process::exit(1);
			}
			break;
		}
	}
	println!("ran {ran} accepted mutants; {} looped and were skipped; no memory errors", hung.len());
}
