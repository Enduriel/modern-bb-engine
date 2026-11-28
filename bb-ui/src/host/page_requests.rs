//! The page's requests on their way: every resource it asked for (an XHR, a `fetch`, a
//! picture, a script, from `coui://` or the network) whose load hasn't completed.
//!
//! Their answers reach the page as tasks on its main thread, which a resting page
//! ([`page_rest`](super::page_rest)) holds: a request sent from a call into a resting
//! page changed nothing the page could report, so it went on resting, and the answer
//! waited until something else woke it. The browser process sees every request start
//! and complete (on its IO thread), so the game counts them here: the page keeps its
//! turns while any is on its way, and a completed one is a finished load, which gives
//! the page the turns to take it in.
//!
//! Only a request younger than [`YOUNG`] keeps the page's turns. Some stay open as long
//! as the page wants them to (an `EventSource`, a long poll, a media element loading in
//! the background): counted for as long as they are open, one would keep the page from
//! ever resting, a turn every frame for the whole session. Past [`YOUNG`], a request
//! still wakes the page when its response begins, and again when it completes: the
//! response's beginning is the one that matters, since the page's main thread takes it
//! in before the rest comes, and until then the load doesn't complete (counted at
//! completion only, an answer that came after [`YOUNG`] never reached a resting page).
//! What reaches the page after that while the request is open (an `EventSource`'s
//! messages, an XHR's progress) waits for its next turn: a timer coming due, input, a
//! call from the scripts.
//!
//! Not seen here: a WebSocket's messages (they aren't resource requests).

use std::collections::HashMap;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use cef::sys::cef_return_value_t;
use cef::*;

use super::client::Shared;

/// How long a request on its way keeps the page's turns. The requests a page waits on
/// to go on (`coui://` files, a local tool's server, a test runner's collector) are
/// answered within milliseconds, a slow one in a few hundred (`ui_window` checks one
/// answered after 300 ms); one open longer than this is most likely open on purpose
/// (see the module notes), and its response wakes the page anyway.
pub(super) const YOUNG: Duration = Duration::from_secs(1);

/// The requests on their way, by Chromium's identifier for each, with when each
/// started. A map, not a count: a redirected request may start again under the same
/// identifier, and is still the request that started first.
#[derive(Default)]
pub(super) struct InFlight(Mutex<HashMap<u64, Instant>>);

impl InFlight {
	fn ids(&self) -> std::sync::MutexGuard<'_, HashMap<u64, Instant>> {
		self.0.lock().unwrap_or_else(|e| e.into_inner())
	}

	pub fn started(&self, id: u64) {
		self.started_at(id, Instant::now());
	}

	fn started_at(&self, id: u64, at: Instant) {
		self.ids().entry(id).or_insert(at);
	}

	pub fn completed(&self, id: u64) {
		self.ids().remove(&id);
	}

	/// Whether a request that started less than [`YOUNG`] before `now` is on its way.
	pub fn any_young(&self, now: Instant) -> bool {
		self.ids().values().any(|&started| now.saturating_duration_since(started) < YOUNG)
	}
}

wrap_resource_request_handler! {
	struct Watch {
		shared: Arc<Shared>,
	}

	impl ResourceRequestHandler {
		fn on_before_resource_load(
			&self,
			_browser: Option<&mut Browser>,
			_frame: Option<&mut Frame>,
			request: Option<&mut Request>,
			_callback: Option<&mut Callback>,
		) -> ReturnValue {
			if let Some(request) = request {
				self.shared.requests.started(request.identifier());
			}
			cef_return_value_t::RV_CONTINUE.into()
		}

		fn on_resource_response(
			&self,
			_browser: Option<&mut Browser>,
			_frame: Option<&mut Frame>,
			_request: Option<&mut Request>,
			_response: Option<&mut Response>,
		) -> ::std::os::raw::c_int {
			// Its response has begun: the page's main thread takes it in before the rest
			// of it comes and the load completes, so this gives the page its turns too.
			self.shared.loads_finished.fetch_add(1, Ordering::Relaxed);
			0
		}

		fn on_resource_load_complete(
			&self,
			_browser: Option<&mut Browser>,
			_frame: Option<&mut Frame>,
			request: Option<&mut Request>,
			_response: Option<&mut Response>,
			_status: UrlrequestStatus,
			_received_content_length: i64,
		) {
			if let Some(request) = request {
				self.shared.requests.completed(request.identifier());
			}
			// Completed or failed: the page has the end of a response to take in.
			self.shared.loads_finished.fetch_add(1, Ordering::Relaxed);
		}
	}
}

/// The handler that counts the page's requests into `shared`; it changes none.
pub(super) fn watch(shared: Arc<Shared>) -> ResourceRequestHandler {
	Watch::new(shared)
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn requests_are_on_their_way_until_each_completes() {
		let requests = InFlight::default();
		let now = Instant::now();
		assert!(!requests.any_young(now));
		requests.started_at(7, now);
		requests.started_at(9, now);
		// A redirect starts the same request again.
		requests.started_at(7, now);
		requests.completed(7);
		assert!(requests.any_young(now));
		requests.completed(9);
		assert!(!requests.any_young(now));
		// One that completes without having been seen to start.
		requests.completed(11);
		assert!(!requests.any_young(now));
	}

	/// A request that stays open (an `EventSource`, a long poll) stops keeping the
	/// page's turns once it is [`YOUNG`] old; a younger one still does. A redirect late
	/// in a request's life doesn't make it young again.
	#[test]
	fn a_request_open_for_long_lets_the_page_rest() {
		let requests = InFlight::default();
		let start = Instant::now();
		requests.started_at(1, start);
		assert!(requests.any_young(start + YOUNG - Duration::from_millis(1)));
		assert!(!requests.any_young(start + YOUNG));
		requests.started_at(1, start + YOUNG);
		assert!(!requests.any_young(start + YOUNG));
		requests.started_at(2, start + YOUNG);
		assert!(requests.any_young(start + YOUNG));
		requests.completed(2);
		assert!(!requests.any_young(start + 2 * YOUNG));
	}
}
