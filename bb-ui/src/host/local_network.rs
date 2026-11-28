//! The page's requests to this machine and its network.
//!
//! Chromium asks the user before a page reaches a server on this machine
//! (`http://127.0.0.1:<port>`) or on the local network: its Local Network Access checks
//! hold the request until a permission prompt is answered. The offscreen page shows no
//! prompt, so the request waited on an answer nobody could give: it never reached the
//! server, and the page heard nothing of it, neither an answer nor an error. The
//! original's page asks nobody (Coherent's WebKit has no such check), and mods' JS and
//! the tools around them (a test runner's collector) send to local servers. So the
//! prompt is answered here, at once: the game's own pages (`coui://`) may. Anything else
//! in the page (a frame from the web) is left to Chromium's default, as before.
//!
//! Chromium asks again for every request, and remembers no answer.

use cef::sys::cef_permission_request_result_t as Answer;
use cef::sys::cef_permission_request_types_t as Kind;
use cef::*;

use crate::coui::SCHEME;

/// The permissions the checks ask for: one for this machine, one for the local network,
/// and the single one they were before Chromium split it.
const LOCAL: u32 = Kind::CEF_PERMISSION_TYPE_LOOPBACK_NETWORK as u32
	| Kind::CEF_PERMISSION_TYPE_LOCAL_NETWORK as u32
	| Kind::CEF_PERMISSION_TYPE_LOCAL_NETWORK_ACCESS_DEPRECATED as u32;

/// Whether a prompt for `permissions`, asked by a page at `origin`, is answered here
/// with a yes: one for local requests only, from one of the game's own pages.
fn allowed(origin: &str, permissions: u32) -> bool {
	let own = origin
		.strip_prefix(SCHEME)
		.is_some_and(|rest| rest.starts_with("://"));
	own && permissions != 0 && permissions & !LOCAL == 0
}

wrap_permission_handler! {
	struct LocalRequests;

	impl PermissionHandler {
		fn on_show_permission_prompt(
			&self,
			_browser: Option<&mut Browser>,
			_prompt_id: u64,
			requesting_origin: Option<&CefString>,
			requested_permissions: u32,
			callback: Option<&mut PermissionPromptCallback>,
		) -> ::std::os::raw::c_int {
			let origin = requesting_origin.map(|origin| origin.to_string()).unwrap_or_default();
			let Some(callback) = callback else { return 0 };
			if !allowed(&origin, requested_permissions) {
				return 0;
			}
			callback.cont(Answer::CEF_PERMISSION_RESULT_ACCEPT.into());
			1
		}
	}
}

/// The page's answer to Chromium's permission prompts.
pub(super) fn permission_handler() -> PermissionHandler {
	LocalRequests::new()
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn the_game_s_pages_may_send_local_requests() {
		let loopback = Kind::CEF_PERMISSION_TYPE_LOOPBACK_NETWORK as u32;
		let network = Kind::CEF_PERMISSION_TYPE_LOCAL_NETWORK as u32;
		assert!(allowed("coui://ui/", loopback));
		assert!(allowed("coui://ui/", network));
		assert!(allowed("coui://ui/", loopback | network));
		assert!(allowed("coui://ui/", Kind::CEF_PERMISSION_TYPE_LOCAL_NETWORK_ACCESS_DEPRECATED as u32));
	}

	#[test]
	fn nothing_else_is_answered() {
		let loopback = Kind::CEF_PERMISSION_TYPE_LOOPBACK_NETWORK as u32;
		// Other pages: a frame from the web, a scheme that only starts like ours.
		assert!(!allowed("https://example.com/", loopback));
		assert!(!allowed("couix://ui/", loopback));
		assert!(!allowed("", loopback));
		// Other permissions, alone or along with a local one.
		let camera = Kind::CEF_PERMISSION_TYPE_CAMERA_STREAM as u32;
		assert!(!allowed("coui://ui/", camera));
		assert!(!allowed("coui://ui/", camera | loopback));
		assert!(!allowed("coui://ui/", 0));
	}
}
