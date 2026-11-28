//! The page's own requests to a server on this machine, as a mod's JS sends them (to a
//! test runner's collector, a tool the player runs), against a local HTTP server: an
//! XHR and a `fetch` reach it and the page gets the answer, at once or when the server
//! takes its time, as in the original. Chromium holds such requests for a permission
//! prompt, which the offscreen page never shows; unanswered, they neither reached the
//! server nor failed. Skips if there is no Steam install.
//!
//! Run: `cargo test -p bb-ui --features cef --test page_requests_ui`
//!
//! A plain `main` (`harness = false`): Chromium re-runs this binary for its child
//! processes, and CEF can only start once per process.

use std::path::Path;
use std::process::ExitCode;
use std::time::Duration;

use bb_engine::harness::STEAM_DATA_DIR;
use bb_ui::host::{Echo, HostConfig, UiSession};

#[path = "support/gpu_page.rs"]
mod gpu_page;
#[path = "support/local_server.rs"]
mod local_server;

use local_server::LocalServer;

const NAME: &str = "the_page_s_requests_reach_a_local_server";

/// The requests: a name, the JS that sends it to `URL` and passes what came back
/// (`<status> <body>`) to `done`, and what the server reads of it.
const REQUESTS: [(&str, &str, &str); 4] = [
	(
		"sent",
		"var x = new XMLHttpRequest();
		x.onreadystatechange = function () { if (x.readyState === 4) done(x.status + ' ' + x.responseText); };
		x.open('POST', URL, true);
		x.send('hello');",
		"POST /sent hello",
	),
	(
		"slow?after=300",
		"var x = new XMLHttpRequest();
		x.onreadystatechange = function () { if (x.readyState === 4) done(x.status + ' ' + x.responseText); };
		x.open('POST', URL, true);
		x.send('hello');",
		"POST /slow?after=300 hello",
	),
	(
		"got",
		"var x = new XMLHttpRequest();
		x.onload = function () { done(x.status + ' ' + x.responseText); };
		x.onerror = function () { done('error'); };
		x.open('GET', URL, true);
		x.send();",
		"GET /got ",
	),
	(
		"fetched",
		"fetch(URL, { method: 'POST', body: 'hello' })
			.then(function (r) { return r.text().then(function (text) { done(r.status + ' ' + text); }); })
			.catch(function (e) { done('error ' + e); });",
		"POST /fetched hello",
	),
];

fn check(data_dir: &Path) -> Result<(), String> {
	let config = HostConfig { sink: Some(gpu_page::sink()?), ..HostConfig::default() };
	let session = UiSession::start(data_dir, config, Echo::Off)?;
	let server = LocalServer::start()?;
	for (index, (target, code, request)) in REQUESTS.iter().enumerate() {
		session.eval(&format!(
			"window.__bbAnswers = window.__bbAnswers || []; window.__bbAnswers[{index}] = null;
			(function (URL, done) {{ {code} }})('http://127.0.0.1:{port}/{target}', function (answer) {{
				window.__bbAnswers[{index}] = answer;
			}}); 0",
			port = server.port,
		))?;
		let answer = || session.eval(&format!("window.__bbAnswers[{index}]"));
		session.pump_until(Duration::from_secs(5), |_| answer().is_ok_and(|a| a.as_str().is_some()));
		let arrived = server.requests().contains(&request.to_string());
		match answer()?.as_str() {
			Some("200 ok") if arrived => {}
			Some(answer) => {
				return Err(format!("the page's request {target} was answered {answer:?}; the server read {:?}", server.requests()));
			}
			None => {
				return Err(format!(
					"the page never heard of its request {target}, which {} the server",
					if arrived { "reached" } else { "never reached" }
				));
			}
		}
	}
	println!("  the page's XHRs and fetch to 127.0.0.1:{} reached the server and were answered", server.port);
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
