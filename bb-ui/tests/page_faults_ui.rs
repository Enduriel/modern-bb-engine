//! What the page may do wrong, or the game to it, without the game going wrong: a timer
//! cleared by another timer of the same frame's batch never runs. Skips if there is no
//! Steam install.
//!
//! Run: `cargo test -p bb-ui --features cef --test page_faults_ui`
//!
//! A plain `main` (`harness = false`): Chromium re-runs this binary for its child
//! processes, and CEF can only start once per process.

use std::path::Path;
use std::process::ExitCode;
use std::time::{Duration, Instant};

use bb_engine::harness::STEAM_DATA_DIR;
use bb_ui::host::{Echo, HostConfig, UiSession};

#[path = "support/gpu_page.rs"]
mod gpu_page;

const NAME: &str = "page_faults_leave_the_game_right";

fn ensure(condition: bool, what: impl std::fmt::Display) -> Result<(), String> {
	if condition { Ok(()) } else { Err(what.to_string()) }
}

/// A timer cleared never runs (HTML's timers, old WebKit's too), also one that came due
/// with the timer that clears it: both wait for the same frame's turn (`page_work.js`),
/// as a `callSQ` callback that hides a tooltip and the tooltip's show timer do. An
/// interval cleared the same way doesn't run once more; a timer nobody cleared runs.
fn cleared_timers_of_a_frames_batch_never_run(session: &UiSession) -> Result<(), String> {
	// Frames run: from here on the page's timers wait for a frame's turn.
	session.run_frames(0.1)?;
	session.eval(
		"(function () {
			window.__bbCleared = [];
			var later, every;
			setTimeout(function () { __bbCleared.push('first'); clearTimeout(later); clearInterval(every); }, 0);
			later = setTimeout(function () { __bbCleared.push('cleared timeout'); }, 0);
			every = setInterval(function () { __bbCleared.push('cleared interval'); clearInterval(every); }, 1);
			setTimeout(function () { __bbCleared.push('last'); }, 0);
			return 0;
		})()",
	)?;
	session.run_frames(0.3)?;
	let ran = session.eval("window.__bbCleared.join(', ')")?;
	ensure(ran.as_str() == Some("first, last"), format!("of a frame's timers, these ran: {}", ran.to_text()))
}

fn check(data_dir: &Path) -> Result<(), String> {
	let config = HostConfig { sink: Some(gpu_page::sink()?), ..HostConfig::default() };
	let session = UiSession::start(data_dir, config, Echo::Off)?;
	session.boot_menu()?;
	let deadline = Instant::now() + Duration::from_secs(10);
	while !session.visible_buttons()?.iter().any(|b| b == "New Campaign") {
		ensure(Instant::now() < deadline, "the main menu never showed")?;
		session.run_frames(0.1)?;
	}
	cleared_timers_of_a_frames_batch_never_run(&session)?;
	Ok(())
}

fn main() -> ExitCode {
	if let Some(code) = bb_ui::host::run_subprocess() {
		return ExitCode::from(code.clamp(0, 255) as u8);
	}
	// A runner's `--list` (cargo-nextest's), answered before a display starts.
	if let Some(code) = bb_engine::harness::list_case(NAME) {
		return code;
	}
	// Chromium paints the page through a display connection: a headless gamescope's.
	bb_ui::host::with_display(run_main)
}

fn run_main() -> ExitCode {
	let data_dir = Path::new(STEAM_DATA_DIR);
	if !data_dir.exists() {
		return bb_engine::harness::skip_case(NAME, format!("{} not present", data_dir.display()));
	}
	match check(data_dir) {
		Ok(()) => {
			println!("test {NAME} ... ok");
			ExitCode::SUCCESS
		}
		Err(error) => {
			println!("test {NAME} ... FAILED\n{error}");
			ExitCode::FAILURE
		}
	}
}
