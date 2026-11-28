//! What the parity tests share: the goldens and the divergence lists under `parity/`,
//! and the comparison's summary (see `parity/README.md`). Lines are compared as bb-test
//! compares them (`bb_test_core::compare`), so a golden and a run of bb-test agree on
//! what differs.

#![allow(dead_code)]

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use bb_test_core::compare::{self, Divergences, Report};
use bb_test_core::test_file::Compare;

/// The repo's `parity/` directory.
pub fn parity_dir() -> PathBuf {
	Path::new(env!("CARGO_MANIFEST_DIR")).join("../parity")
}

/// The golden of `probe`, captured from the original: its lines without the `#`
/// comments, whitespace collapsed. None if it hasn't been captured.
pub fn golden_lines(probe: &str) -> Option<Vec<String>> {
	let path = parity_dir().join("goldens").join(format!("{probe}.txt"));
	Some(compare::expected_lines(&std::fs::read_to_string(path).ok()?))
}

/// One parity test's comparison of our output with the goldens.
pub struct Parity {
	/// The known, accepted differences: `parity/divergences.txt` (deliberate or
	/// unmatchable) and `parity/missing_natives.txt` (natives the original binds that we
	/// don't yet), as `probe | key | reason`.
	divergences: Divergences,
	report: Report,
	/// The probes compared, for judging which `*` entries went unused.
	compared: BTreeSet<String>,
	uncaptured: Vec<String>,
}

impl Parity {
	pub fn new() -> Parity {
		let lists = [parity_dir().join("divergences.txt"), parity_dir().join("missing_natives.txt")];
		let lists: Vec<&Path> = lists.iter().map(PathBuf::as_path).collect();
		Parity {
			divergences: Divergences::read(&lists).expect("the divergence lists"),
			report: Report::default(),
			compared: BTreeSet::new(),
			uncaptured: Vec::new(),
		}
	}

	/// Compares `probe`'s lines in our engine with its golden. A probe without one is
	/// reported, and doesn't fail.
	pub fn compare(&mut self, probe: &str, ours: &[String], how: Compare) {
		let Some(golden) = golden_lines(probe) else {
			self.uncaptured.push(probe.to_string());
			return;
		};
		self.compared.insert(probe.to_string());
		compare::compare(probe, &golden, ours, how, &self.divergences, "original", &mut self.report);
	}

	/// Fails `probe` for each failure the harness's lines report (`PROBE_FAIL`,
	/// `PROBE_CHECK_FAIL`), as bb-test fails a test for them.
	pub fn failures(&mut self, probe: &str, failures: &[String]) {
		self.report.mismatches.extend(failures.iter().map(|failure| format!("{probe} | {failure}")));
	}

	/// Prints the summary and fails on any mismatch or stale divergence (a listed key that
	/// now matches, or a `*` entry that excused nothing).
	pub fn finish(self) {
		eprintln!(
			"parity: {} checks, {} known divergences, {} mismatches, {} uncaptured probes",
			self.report.checked,
			self.report.diverged,
			self.report.mismatches.len(),
			self.uncaptured.len()
		);
		for name in &self.uncaptured {
			eprintln!("  no golden for {name} (run parity/capture.py)");
		}
		let unused = self.divergences.unused_globs(&self.compared);
		let problems: Vec<String> = self.report.mismatches.into_iter().chain(self.report.stale).chain(unused).collect();
		assert!(problems.is_empty(), "parity differences:\n{}", problems.join("\n"));
	}
}
