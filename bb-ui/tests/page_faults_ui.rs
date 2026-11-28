//! What the page may do wrong, or the game to it, without the game going wrong: a timer
//! cleared by another timer of the same frame's batch never runs. Last, the page's
//! renderer process is killed: the game's frames end with an error for the player, and
//! nothing waits on the dead page. Skips if there is no Steam install.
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

/// The page's renderer process: the child of this one that Chromium started as one.
#[cfg(unix)]
fn renderer_pid() -> Result<String, String> {
	let children = std::process::Command::new("pgrep")
		.args(["-P", &std::process::id().to_string(), "-f", "--", "--type=renderer"])
		.output()
		.map_err(|e| format!("pgrep: {e}"))?;
	let pids = String::from_utf8_lossy(&children.stdout).trim().to_string();
	ensure(!pids.is_empty() && !pids.contains('\n'), format!("the page's renderer process wasn't found: {pids:?}"))?;
	Ok(pids)
}

/// End the page's renderer process as a crash or the system's memory killer does:
/// whether it was (on a system without the tools to, the check is skipped).
#[cfg(unix)]
fn kill_renderer() -> Result<bool, String> {
	let killed = std::process::Command::new("kill").args(["-9", &renderer_pid()?]).status().map_err(|e| format!("kill: {e}"))?;
	ensure(killed.success(), "the page's renderer process couldn't be killed")?;
	Ok(true)
}

#[cfg(not(unix))]
fn kill_renderer() -> Result<bool, String> {
	bb_engine::harness::skip("ending the page's renderer process takes pgrep and kill");
	Ok(false)
}

/// The page's renderer process dies (a crash, or a machine out of memory ending it):
/// the game's frames end with an error that tells the player what happened and what to
/// do, which `bb` shows in a window, where they went on drawing a dead page; and from
/// then on nothing waits on the page (a call into it took 5 s to fail, each time).
fn a_dead_renderer_ends_the_game_and_holds_nothing_up(session: &UiSession) -> Result<(), String> {
	ensure(session.host().page_gone().is_none() && session.page_alive().is_ok(), "the page is gone before it was killed")?;
	if !kill_renderer()? {
		return Ok(());
	}
	let start = Instant::now();
	let error = loop {
		match session.step_unparked(1000.0 / 60.0) {
			Err(error) => break error,
			Ok(_) => ensure(start.elapsed() < Duration::from_secs(3), "the game's frames went on for 3 s after the page's process died")?,
		}
		std::thread::sleep(Duration::from_millis(16));
	};
	ensure(
		error.starts_with(bb_ui::host::PAGE_GONE) && error.contains("Start the game again"),
		format!("the frame's error doesn't tell the player what to do: {error}"),
	)?;
	ensure(error.matches("code").count() == 1, format!("the frame's error doesn't say the exit code once: {error}"))?;
	ensure(session.host().page_gone().is_some(), "the host doesn't say why the page went")?;
	let logged = session.log().iter().any(|line| line.level == "error" && line.text.starts_with("the page crashed"));
	ensure(logged, "the crash isn't in the page's log")?;
	// What would wait on the page fails at once.
	let call = Instant::now();
	let answer = session.eval("1");
	session.engine().run_script("::Tooltip.hide();", "a script calling the page")?;
	session.park();
	ensure(answer.is_err(), format!("the dead page answered {answer:?}"))?;
	ensure(call.elapsed() < Duration::from_secs(1), format!("calls into the dead page took {:?}", call.elapsed()))?;
	println!("  the renderer killed: {error}");
	Ok(())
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
	// Last: it leaves no page.
	a_dead_renderer_ends_the_game_and_holds_nothing_up(&session)?;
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
