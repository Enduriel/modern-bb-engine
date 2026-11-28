//! What checking every script's bytecode with the verifier (`squirrel::bytecode::verify`)
//! would cost at load, and whether all of it passes: over the game's own archives and
//! the reference mod corpus.
//!
//! Three sets: vanilla's `.cnut`s (transcoded), the corpus's `.cnut`s (transcoded), and
//! the corpus's `.nut`s compiled by a bare VM (what the script cache keeps for them).
//! For each: files and functions, the deepest nesting of functions, the functions the
//! verifier rejects, and the time of each stage over the whole set (best of `--runs`,
//! default 5): the transcode, the VM's own load of the bytecode, and what verifying
//! adds, which is decoding the stream into functions and checking each.
//!
//! `cargo run --release -p bb-engine --example verify_cost -- [--data DIR] [--runs N]`

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use bb_engine::{DatArchive, transcode_cnut};
use squirrel::SQVM;
use squirrel::bytecode::{FunctionProto, decode, verify};

/// One script's bytecode in our format, and where it came from.
struct Script {
	from: String,
	bytecode: Vec<u8>,
}

#[derive(Default)]
struct Set {
	scripts: Vec<Script>,
	/// The `.cnut`s as the archives hold them (to time the transcode).
	cnuts: Vec<Vec<u8>>,
	/// Files that gave no bytecode (a transcode or compile that failed).
	unusable: Vec<String>,
}

fn entries(archives: &[PathBuf], extension: &str) -> Vec<(String, Vec<u8>)> {
	let mut out = Vec::new();
	for path in archives {
		let mut archive = DatArchive::open(path).unwrap_or_else(|e| panic!("{e}"));
		let file = path.file_name().unwrap().to_string_lossy().into_owned();
		for name in archive.names().into_iter().filter(|n| n.ends_with(extension)) {
			match archive.read(&name) {
				Some(bytes) => out.push((format!("{file}: {name}"), bytes)),
				None => eprintln!("unreadable: {file}: {name}"),
			}
		}
	}
	out
}

fn transcoded(archives: &[PathBuf]) -> Set {
	let mut set = Set::default();
	for (from, cnut) in entries(archives, ".cnut") {
		match transcode_cnut(&cnut) {
			Ok(bytecode) => {
				set.scripts.push(Script { from, bytecode });
				set.cnuts.push(cnut);
			}
			Err(e) => set.unusable.push(format!("{from}: {e}")),
		}
	}
	set
}

fn compiled(archives: &[PathBuf]) -> Set {
	let mut set = Set::default();
	let vm = SQVM::new(1024);
	for (from, source) in entries(archives, ".nut") {
		let closure = vm.compile(&String::from_utf8_lossy(&source), &from);
		match closure.and_then(|c| c.write_closure(&vm)) {
			Ok(bytecode) => set.scripts.push(Script { from, bytecode }),
			Err(e) => set.unusable.push(format!("{from}: {e}")),
		}
	}
	set
}

/// Every function of `proto`, itself first, with how deep it is nested (1 for a script's
/// top level).
fn each_function<'a>(proto: &'a FunctionProto, depth: usize, f: &mut impl FnMut(&'a FunctionProto, usize)) {
	f(proto, depth);
	for child in &proto.functions {
		each_function(child, depth + 1, f);
	}
}

fn best(runs: usize, mut f: impl FnMut()) -> Duration {
	(0..runs)
		.map(|_| {
			let start = Instant::now();
			f();
			start.elapsed()
		})
		.min()
		.unwrap()
}

fn ms(d: Duration) -> String {
	format!("{:.1} ms", d.as_secs_f64() * 1e3)
}

fn report(title: &str, set: &Set, runs: usize) {
	println!("== {title}");
	let protos: Vec<FunctionProto> = set.scripts.iter().map(|s| decode(&s.bytecode).unwrap_or_else(|e| panic!("{}: {e}", s.from))).collect();
	let (mut functions, mut instructions, mut deepest, mut deepest_in) = (0usize, 0usize, 0usize, String::new());
	let mut rejected = Vec::new();
	for (script, proto) in set.scripts.iter().zip(&protos) {
		each_function(proto, 1, &mut |function, depth| {
			functions += 1;
			instructions += function.instructions.len();
			if depth > deepest {
				deepest = depth;
				deepest_in = script.from.clone();
			}
			if let Err(e) = verify(function) {
				rejected.push(format!("{}: {} (line {}): {e}", script.from, function.name_text().unwrap_or_else(|| "(anonymous)".into()), function.first_line()));
			}
		});
	}
	let bytes: usize = set.scripts.iter().map(|s| s.bytecode.len()).sum();
	println!("files: {} ({:.1} MB of bytecode), not usable: {}", set.scripts.len(), bytes as f64 / 1e6, set.unusable.len());
	for line in set.unusable.iter().take(5) {
		println!("  not usable: {line}");
	}
	println!("functions: {functions}, instructions: {instructions}");
	println!("deepest nesting: {deepest} ({deepest_in})");
	println!("rejected by the verifier: {} of {functions}", rejected.len());
	for line in rejected.iter().take(20) {
		println!("  rejected: {line}");
	}
	if !set.cnuts.is_empty() {
		let transcode = best(runs, || {
			for cnut in &set.cnuts {
				std::hint::black_box(transcode_cnut(cnut).unwrap());
			}
		});
		println!("transcode (decrypt + widen): {}", ms(transcode));
	}
	let load = best(runs, || {
		let vm = SQVM::new(1024);
		for script in &set.scripts {
			std::hint::black_box(vm.load_closure(&script.bytecode).unwrap());
		}
	});
	println!("VM load of the bytecode: {}", ms(load));
	let decoding = best(runs, || {
		for script in &set.scripts {
			std::hint::black_box(decode(&script.bytecode).unwrap());
		}
	});
	let verifying = best(runs, || {
		for proto in &protos {
			each_function(proto, 1, &mut |function, _| {
				let _ = std::hint::black_box(verify(function));
			});
		}
	});
	println!("verifying: {} (decode {} + verify {})", ms(decoding + verifying), ms(decoding), ms(verifying));
	println!();
}

fn main() {
	let args: Vec<String> = std::env::args().collect();
	let arg = |name: &str| args.iter().position(|a| a == name).and_then(|i| args.get(i + 1)).cloned();
	let data = arg("--data").unwrap_or_else(|| bb_engine::harness::STEAM_DATA_DIR.to_string());
	let runs = arg("--runs").and_then(|n| n.parse().ok()).unwrap_or(5);
	let vanilla = bb_engine::harness::data_archives(Path::new(&data)).unwrap_or_else(|e| panic!("{data}: {e}"));
	let corpus = bb_engine::mod_corpus::reference().unwrap_or_else(|e| panic!("{e}"));
	report("vanilla .cnut", &transcoded(&vanilla), runs);
	report("mod corpus .cnut", &transcoded(corpus.mods()), runs);
	report("mod corpus .nut, compiled", &compiled(corpus.mods()), runs);
}
