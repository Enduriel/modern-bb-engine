//! The game's video mode put on the window: the monitor it's on, and the window set to
//! a [`Placement`] (see `bb_app::display`). Sizes here are the game's screen's, in the
//! system's units (`bb_app::screen_scale`: points on macOS, pixels elsewhere).

use bb_app::display::{Desktop, MIN_WINDOW, MonitorMode, Placement};
#[cfg(target_os = "macos")]
use bb_app::point_modes;
use bb_app::screen_scale;
use winit::dpi::{LogicalSize, PhysicalSize, Size};
use winit::event_loop::ActiveEventLoop;
use winit::monitor::{MonitorHandle, VideoModeHandle};
use winit::window::{Fullscreen, Window, WindowAttributes};

/// The size a game starts in without a monitor to go by.
const NO_MONITOR: (u32, u32) = (1920, 1080);

/// A size of the game's screen as the window's: points on macOS, pixels elsewhere.
fn window_size(width: u32, height: u32) -> Size {
	if screen_scale::IN_POINTS {
		LogicalSize::new(f64::from(width), f64::from(height)).into()
	} else {
		PhysicalSize::new(width, height).into()
	}
}

/// A monitor and its modes, in the game's screen's units.
pub struct Monitor {
	handle: Option<MonitorHandle>,
	pub size: (u32, u32),
	/// Its refresh rate now, if the system says.
	pub refresh_millihertz: Option<u32>,
	pub modes: Vec<MonitorMode>,
	handles: Vec<VideoModeHandle>,
}

impl Monitor {
	/// The monitor a new window opens on: the primary one, or the first (Wayland names
	/// none primary).
	pub fn primary(event_loop: &ActiveEventLoop) -> Monitor {
		Monitor::of(event_loop.primary_monitor().or_else(|| event_loop.available_monitors().next()))
	}

	/// The monitor `window` is on, or as [`Monitor::primary`] when the system hasn't
	/// said (a Wayland surface that hasn't entered an output).
	pub fn of_window(window: &Window) -> Monitor {
		let handle = window.current_monitor();
		Monitor::of(handle.or_else(|| window.primary_monitor()).or_else(|| window.available_monitors().next()))
	}

	fn of(handle: Option<MonitorHandle>) -> Monitor {
		// winit's sizes are pixels, a mode's too (the monitor's in points at its present
		// scale on macOS).
		let scale = screen_scale::of(handle.as_ref().map_or(1.0, |m| m.scale_factor()));
		let handles: Vec<VideoModeHandle> = handle.iter().flat_map(|m| m.video_modes()).collect();
		let modes = handles
			.iter()
			.map(|m| {
				let (width, height) = screen_scale::to_screen((m.size().width, m.size().height), scale);
				MonitorMode {
					width,
					height,
					bits: m.bit_depth(),
					refresh_millihertz: m.refresh_rate_millihertz(),
				}
			})
			.collect();
		let size = handle.as_ref().map(|m| m.size()).filter(|s| s.width > 0 && s.height > 0);
		let size = size.map_or(NO_MONITOR, |s| screen_scale::to_screen((s.width, s.height), scale));
		// macOS: the modes' sizes in points (see `bb_app::point_modes`); fullscreen is
		// borderless there, so no mode is switched to.
		#[cfg(target_os = "macos")]
		let (modes, handles) = {
			use winit::platform::macos::MonitorHandleExtMacOS;
			let refresh_millihertz = handle.as_ref().and_then(|m| m.refresh_rate_millihertz()).unwrap_or(0);
			match handle.as_ref().and_then(|m| point_modes::of_display(m.native_id())) {
				Some(listed) => {
					let modes = point_modes::sizes(&listed, size)
						.into_iter()
						.map(|(width, height)| MonitorMode {
							width,
							height,
							bits: 32,
							refresh_millihertz,
						})
						.collect();
					(modes, Vec::new())
				}
				None => (modes, handles),
			}
		};
		Monitor {
			size,
			refresh_millihertz: handle.as_ref().and_then(|m| m.refresh_rate_millihertz()).filter(|&mhz| mhz > 0),
			handle,
			modes,
			handles,
		}
	}

	/// The monitor as it is now, for [`Placement::of`]: the desktop's, unless the game
	/// has it in a mode of its own (exclusive fullscreen).
	pub fn desktop(&self) -> Desktop<'_> {
		Desktop {
			size: self.size,
			refresh_millihertz: self.refresh_millihertz,
			modes: &self.modes,
		}
	}

	/// Its resolutions, for the Options screen.
	pub fn resolutions(&self) -> Vec<(i64, i64)> {
		let mut sizes: Vec<(i64, i64)> = self
			.modes
			.iter()
			.map(|m| (i64::from(m.width), i64::from(m.height)))
			.chain([(i64::from(self.size.0), i64::from(self.size.1))])
			.collect();
		sizes.sort();
		sizes.dedup();
		sizes
	}

	fn fullscreen(&self, placement: Placement) -> Option<Fullscreen> {
		match placement {
			Placement::Exclusive(i) => self.handles.get(i).cloned().map(Fullscreen::Exclusive),
			Placement::Borderless => Some(Fullscreen::Borderless(self.handle.clone())),
			Placement::Window { .. } => None,
		}
	}
}

/// A new window's attributes for `placement` on `monitor`, for a screen of `size` (in
/// the screen's units). A
/// fullscreen window asks for the screen's size too, for a system that leaves its size
/// to it (gamescope does).
pub fn attributes(placement: Placement, monitor: &Monitor, size: (u32, u32)) -> WindowAttributes {
	let attributes = bb_app::icon::with_icon(Window::default_attributes().with_title("Battle Brothers").with_resizable(true));
	match placement {
		Placement::Window { decorated, width, height } => attributes
			.with_decorations(decorated)
			.with_min_inner_size(window_size(MIN_WINDOW.0, MIN_WINDOW.1))
			.with_inner_size(window_size(width, height)),
		_ => attributes
			.with_inner_size(window_size(size.0, size.1))
			.with_fullscreen(monitor.fullscreen(placement)),
	}
}

/// Put `window` in `placement` on `monitor`, for a screen of `size` (in the screen's
/// units); the size it took at once (in pixels), if it did (the system reports it later otherwise, as a resize). Going
/// fullscreen, it asks for the screen's size first, as [`attributes`] does.
pub fn apply(window: &Window, placement: Placement, monitor: &Monitor, size: (u32, u32)) -> Option<PhysicalSize<u32>> {
	match placement {
		Placement::Window { decorated, width, height } => {
			window.set_fullscreen(None);
			window.set_decorations(decorated);
			window.set_resizable(true);
			window.set_min_inner_size(Some(window_size(MIN_WINDOW.0, MIN_WINDOW.1)));
			window.request_inner_size(window_size(width, height))
		}
		_ => {
			window.set_min_inner_size(None::<Size>);
			let took = window.request_inner_size(window_size(size.0, size.1));
			window.set_fullscreen(monitor.fullscreen(placement));
			took
		}
	}
}

/// Put the monitor back in the desktop's mode if the game has it in one of its own
/// (exclusive fullscreen, on X11). The X server keeps a mode a program set once the
/// program is gone, and winit puts the desktop's back only as a window leaves exclusive
/// fullscreen, not as it is destroyed or the process ends: without this the player's
/// desktop stayed in the game's resolution and refresh rate after the game.
pub fn restore_desktop(window: &Window) {
	if matches!(window.fullscreen(), Some(Fullscreen::Exclusive(_))) {
		window.set_fullscreen(None);
		eprintln!("video: the monitor is back in the desktop's mode");
	}
}
