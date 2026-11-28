//! What differs between the systems the window runs on, one small function each.

use winit::event_loop::ActiveEventLoop;

/// Whether a window can take the monitor in a mode of its own (exclusive fullscreen).
/// Wayland has no such thing (winit ignores it there).
#[cfg(all(unix, not(any(target_os = "macos", target_os = "ios", target_os = "android"))))]
pub fn exclusive_fullscreen(event_loop: &ActiveEventLoop) -> bool {
	use winit::platform::wayland::ActiveEventLoopExtWayland;
	!event_loop.is_wayland()
}

/// macOS: no. Its fullscreen is a borderless window in a Space of its own; an exclusive
/// mode switches the display's mode (a 5K Retina display's 5120x2880 is a 1x mode, so
/// the window's scale changed under it and it came out twice the size).
#[cfg(target_os = "macos")]
pub fn exclusive_fullscreen(_event_loop: &ActiveEventLoop) -> bool {
	false
}

/// Windows: no. Direct3D 12 has no exclusive fullscreen: wgpu's swapchain is a flip-model
/// one, which the system already shows without composition (independent flip) when the
/// window covers the monitor. winit's exclusive mode switches the display's mode under
/// it (`ChangeDisplaySettingsExW`) instead, and the first start's mode is the desktop's
/// size at 60 Hz, so a faster monitor is switched to 60 Hz. A player's first start
/// (NVIDIA, 2026-10-22) failed to configure its surface right after (`Surface::configure`:
/// "Invalid surface", as the main menu showed), as wgpu's issue 1781 reports for the
/// same pairing (an exclusive winit window on Direct3D 12, NVIDIA), where it was the only
/// one that failed.
/// Fullscreen is a borderless window over the monitor, the game's screen scaled into it
/// when its size isn't the monitor's (as on Wayland and macOS).
#[cfg(windows)]
pub fn exclusive_fullscreen(_event_loop: &ActiveEventLoop) -> bool {
	false
}

#[cfg(not(any(windows, all(unix, not(any(target_os = "ios", target_os = "android"))))))]
pub fn exclusive_fullscreen(_event_loop: &ActiveEventLoop) -> bool {
	true
}

/// What becomes of the game's window as the game ends, so that a message box shown
/// after it (a start that failed, an error that stopped the game) isn't under a dead
/// window that nothing draws or answers for any more.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WindowEnd {
	/// Left as it is to the process's end: under gamescope's Vulkan layer, which destroys
	/// the window's own `wl_surface` with the surface drawn to it, so the window's
	/// teardown crashes (see `Running::close` in the app). gamescope shows one program's
	/// windows, and the newest over the others.
	Left,
	/// Hidden, then left to the process's end (X11, Windows, macOS).
	Hidden,
	/// Destroyed, the surface drawn to it first: Wayland, where a window can't be hidden
	/// and one that stops answering is soon offered to the player to be killed, the
	/// message box's process with it.
	Destroyed,
}

/// What becomes of `window` as the game ends.
pub fn window_end(window: &winit::window::Window) -> WindowEnd {
	use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
	if gamescope_layer(std::env::var_os("ENABLE_GAMESCOPE_WSI").as_deref()) {
		return WindowEnd::Left;
	}
	match window.window_handle().map(|handle| handle.as_raw()) {
		Ok(RawWindowHandle::Wayland(_)) => WindowEnd::Destroyed,
		_ => WindowEnd::Hidden,
	}
}

/// Whether gamescope's Vulkan layer is on for the game, from `ENABLE_GAMESCOPE_WSI` as
/// gamescope sets it for what it runs (`1`; the Vulkan loader takes the layer in on just
/// that value, but any other than none or `0` counts here, on the safe side).
fn gamescope_layer(enabled: Option<&std::ffi::OsStr>) -> bool {
	enabled.is_some_and(|v| !v.is_empty() && v != "0")
}

/// Whether the monitor's refresh as the system reports it is the pace the window's
/// redraws keep (see `pacing`): macOS reports it from the display's mode and delivers
/// redraws on the window's display cycle. Elsewhere it's measured (gamescope's Wayland
/// reports none, and a compositor's own pace may differ).
pub fn reported_refresh_paces() -> bool {
	cfg!(target_os = "macos")
}

/// Whether the system holds back a redraw asked for after a present until the compositor
/// has taken that frame (Wayland's frame callback, which winit waits for once
/// `pre_present_notify` asked for it): there the compositor paces the frame after a
/// presented one, at the display's refresh (see `pacing`). X11, Windows and macOS hand a
/// redraw over at once (macOS with the window's display cycle, the pace it reports).
#[cfg(all(unix, not(any(target_os = "macos", target_os = "ios", target_os = "android"))))]
pub fn compositor_paces_redraws(event_loop: &ActiveEventLoop) -> bool {
	use winit::platform::wayland::ActiveEventLoopExtWayland;
	event_loop.is_wayland()
}

#[cfg(not(all(unix, not(any(target_os = "macos", target_os = "ios", target_os = "android")))))]
pub fn compositor_paces_redraws(_event_loop: &ActiveEventLoop) -> bool {
	false
}

/// With `BB_ALLOW_TRACE=1`, any process of the user's may attach a debugger to this one
/// (Linux, where Yama's `ptrace_scope` 1 otherwise lets only its ancestors): the window
/// tests read the stacks of a run that hangs. The browser's processes, which run this
/// binary again with the same environment, allow it too.
#[cfg(target_os = "linux")]
pub fn allow_tracing_if_asked() {
	/// `prctl`'s Yama options (`linux/prctl.h`).
	const PR_SET_PTRACER: i32 = 0x5961_6d61;
	const PR_SET_PTRACER_ANY: u64 = u64::MAX;
	unsafe extern "C" {
		fn prctl(option: i32, ...) -> i32;
	}
	if std::env::var_os("BB_ALLOW_TRACE").is_some_and(|v| v != "0") {
		// SAFETY: only marks this process as traceable; a kernel without Yama refuses it.
		unsafe { prctl(PR_SET_PTRACER, PR_SET_PTRACER_ANY) };
	}
}

#[cfg(not(target_os = "linux"))]
pub fn allow_tracing_if_asked() {}

/// The smallest buffer the allocator always takes from the system and gives back when
/// freed: the size of the smallest atlas (2048×1024 RGBA).
#[cfg(all(target_os = "linux", target_env = "gnu"))]
const SYSTEM_BUFFER: i32 = 8 << 20;

/// How many arenas (free lists) the C allocator keeps for the process's threads.
#[cfg(all(target_os = "linux", target_env = "gnu"))]
const ARENAS: i32 = 2;

/// Tune the C allocator for the game's work, before any thread starts (glibc):
/// - Atlases decode on worker threads into buffers of 8 to 64 MiB, which the game's
///   thread frees after uploading them. glibc raises its threshold for taking a buffer
///   straight from the system after each such free (up to 32 MiB), so later buffers
///   come from the workers' arenas instead, and stay held there once freed: on a fresh
///   world (measured 2026-10-14) 393 MB resident, 304 MB with the
///   threshold fixed at 8 MiB (`M_MMAP_THRESHOLD`; the frame cost unchanged). Buffers
///   below it (a frame's vertices, the scripts') stay with the allocator.
/// - glibc gives each thread an arena of its own, up to 8 per core, and memory freed in
///   one stays there: the decode workers', the sound loaders', and those of the
///   browser's threads running in the game's process. Two arenas for all of them
///   (`M_ARENA_MAX`), and for the browser's own processes too (`MALLOC_ARENA_MAX`, read
///   as each starts): with the UI, a fresh world 650 -> 615 MB (PSS, every process),
///   and after three battles 1425 -> 837, the frame cost unchanged; four arenas
///   saved about half as much.
/// Other systems' allocators give buffers this large back by themselves.
#[cfg(all(target_os = "linux", target_env = "gnu"))]
pub fn tune_allocator() {
	/// glibc's `mallopt` parameters (`malloc.h`).
	const M_MMAP_THRESHOLD: i32 = -3;
	const M_ARENA_MAX: i32 = -8;
	unsafe extern "C" {
		fn mallopt(param: i32, value: i32) -> i32;
	}
	// SAFETY: `mallopt` only sets the allocator's parameters, and setting the variable
	// is sound with no other thread running: both happen before any starts.
	unsafe {
		if mallopt(M_MMAP_THRESHOLD, SYSTEM_BUFFER) != 1 || mallopt(M_ARENA_MAX, ARENAS) != 1 {
			eprintln!("allocator: could not set its parameters");
		}
		std::env::set_var("MALLOC_ARENA_MAX", ARENAS.to_string());
	}
}

#[cfg(not(all(target_os = "linux", target_env = "gnu")))]
pub fn tune_allocator() {}

/// Give the C allocator's free memory back to the system, where the game discards a
/// scene (a battle's end, the campaign left, a save loaded) and after the boot: glibc
/// keeps what is freed inside an arena below its top (`malloc_trim` returns those pages
/// too). It is what the second arena (the browser's in-process threads, the decode
/// workers) held after a battle: -25 to -38 MB of the game's process; 0.3-5 ms,
/// behind the loading screen.
/// `BB_TRIM=0` skips it, to compare. Other systems' allocators do this by themselves.
#[cfg(all(target_os = "linux", target_env = "gnu"))]
pub fn trim_allocator() {
	unsafe extern "C" {
		fn malloc_trim(pad: usize) -> std::ffi::c_int;
	}
	if std::env::var_os("BB_TRIM").is_some_and(|v| v == "0") {
		return;
	}
	// SAFETY: `malloc_trim` only returns free pages to the system; any thread may call it.
	unsafe {
		malloc_trim(0);
	}
}

#[cfg(not(all(target_os = "linux", target_env = "gnu")))]
pub fn trim_allocator() {}

/// Open `url` in the system's browser, as the original does for the page's `openURL`:
/// start the system's launcher for it and return without waiting. A thread waits for
/// the launcher instead (no zombie is left); its output goes nowhere, not to the game's
/// terminal. The caller checks the URL first (`bb_ui::web_url::to_open`); it reaches the
/// launcher as one argument, never through a shell.
pub fn open_url(url: &str) -> Result<(), String> {
	use std::process::Stdio;
	let mut command = url_launcher(url).ok_or("no browser launcher on this system")?;
	let program = command.get_program().to_string_lossy().into_owned();
	command.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
	// On Windows the browser it may start must outlive bb's processes' job.
	#[cfg(windows)]
	let child = crate::win_process::job::spawn_outside(&mut command);
	#[cfg(not(windows))]
	let child = command.spawn();
	let mut child = child.map_err(|e| format!("{program}: {e}"))?;
	std::thread::Builder::new()
		.name("url-launcher".into())
		.spawn(move || child.wait())
		.map_err(|e| format!("waiting for {program}: {e}"))?;
	Ok(())
}

/// The command that opens `url` in the system's browser: the desktop's opener
/// (freedesktop's `xdg-open`).
#[cfg(all(unix, not(any(target_os = "macos", target_os = "ios", target_os = "android"))))]
fn url_launcher(url: &str) -> Option<std::process::Command> {
	let mut command = std::process::Command::new("xdg-open");
	command.arg(url);
	Some(command)
}

/// The command that opens `url` in the system's browser: `open`, by its full path.
#[cfg(target_os = "macos")]
fn url_launcher(url: &str) -> Option<std::process::Command> {
	let mut command = std::process::Command::new("/usr/bin/open");
	command.arg(url);
	Some(command)
}

/// The command that opens `url` in the system's browser: the shell's URL handler,
/// through `rundll32` (no `cmd`, so nothing in the URL is a command's syntax). A
/// checked URL has no spaces or quotes, so it reaches the handler as it is.
#[cfg(windows)]
fn url_launcher(url: &str) -> Option<std::process::Command> {
	let mut command = std::process::Command::new("rundll32.exe");
	command.args(["url.dll,FileProtocolHandler", url]);
	Some(command)
}

#[cfg(any(target_os = "ios", target_os = "android", not(any(unix, windows))))]
fn url_launcher(_url: &str) -> Option<std::process::Command> {
	None
}

#[cfg(test)]
mod tests {
	/// The window is left alone wherever gamescope's layer may be on.
	#[test]
	fn gamescopes_layer_is_on_as_gamescope_sets_it() {
		use std::ffi::OsStr;
		assert!(super::gamescope_layer(Some(OsStr::new("1"))));
		assert!(super::gamescope_layer(Some(OsStr::new("true"))), "on the safe side");
		assert!(!super::gamescope_layer(Some(OsStr::new("0"))));
		assert!(!super::gamescope_layer(Some(OsStr::new(""))));
		assert!(!super::gamescope_layer(None));
	}

	/// The launcher gets the URL as its one argument, as it is (never through a shell).
	#[test]
	fn the_launcher_gets_the_url_alone() {
		let url = "https://www.nexusmods.com/battlebrothers/mods/765?tab=files&x=$(id)";
		let command = super::url_launcher(url).expect("a launcher on this system");
		let args: Vec<_> = command.get_args().map(|a| a.to_str().unwrap()).collect();
		let program = command.get_program().to_str().unwrap();
		#[cfg(all(unix, not(any(target_os = "macos", target_os = "ios", target_os = "android"))))]
		assert_eq!((program, args.as_slice()), ("xdg-open", [url].as_slice()));
		#[cfg(target_os = "macos")]
		assert_eq!((program, args.as_slice()), ("/usr/bin/open", [url].as_slice()));
		#[cfg(windows)]
		assert_eq!(
			(program, args.as_slice()),
			("rundll32.exe", ["url.dll,FileProtocolHandler", url].as_slice())
		);
	}
}
