//! How the game's video mode shows on the monitor. As the original's window code
//! (`0x5b5b20`): fullscreen takes the monitor in the mode's size (exclusive), borderless
//! is an undecorated window of the mode's size, and otherwise it's a window with a
//! title bar. Unlike the original's:
//! - A system without exclusive fullscreen (Wayland) gets borderless fullscreen, with
//!   the game's screen kept at the mode's size and scaled to the monitor, its aspect
//!   kept (as Proton shows the original there). So does a monitor without the size.
//! - Fullscreen at the desktop's own size is borderless too: the monitor is already in
//!   that mode, at the refresh rate the player's desktop runs at, so nothing is switched
//!   (and nothing is left to switch back).
//! - An exclusive mode's refresh rate is never below the desktop's while the monitor has
//!   the size that fast ([`Placement::of`]): the original's window asks for a size and
//!   colour depth only, and the system keeps its rate.
//! - A borderless mode of the monitor's size is borderless fullscreen, which the
//!   system then places over the whole monitor.
//! - A window can be resized, and the game's screen follows it (the original's window
//!   can't be), down to [`MIN_WINDOW`].

/// The smallest a window gets: the smallest resolution the Options screen lists
/// (vanilla's `Const.Options.Video.MinResolution`). The UI isn't laid out for less,
/// and the Options screen would list no resolution for a smaller window: its Apply then
/// fails as a whole ("Invalid index"), whatever else was changed.
pub const MIN_WINDOW: (u32, u32) = (1024, 768);

/// One of the monitor's modes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MonitorMode {
	pub width: u32,
	pub height: u32,
	pub bits: u16,
	pub refresh_millihertz: u32,
}

/// The monitor as the desktop has it: its size, its refresh rate if the system says, and
/// the modes it can be switched to.
#[derive(Clone, Copy, Debug)]
pub struct Desktop<'a> {
	pub size: (u32, u32),
	pub refresh_millihertz: Option<u32>,
	pub modes: &'a [MonitorMode],
}

/// Where the game's screen goes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Placement {
	/// The monitor in its mode at this index.
	Exclusive(usize),
	/// Over the whole monitor, in its own mode.
	Borderless,
	/// A window, `decorated` with a title bar (and resizable) or not.
	Window { decorated: bool, width: u32, height: u32 },
}

impl Placement {
	/// Where `mode` goes on `desktop`, given whether the system has exclusive fullscreen.
	///
	/// Fullscreen in a size that isn't the desktop's takes the monitor's mode of that
	/// size (and the mode's colour depth, if there is one) whose refresh rate is:
	/// - the one the mode asks for, if it asks: `RefreshRate` set to anything but the 60
	///   every mode starts with (the original's constructor's; nothing in the game's
	///   scripts or its Options screen sets it, so 60 is nobody's choice). Then the
	///   closest.
	/// - otherwise the desktop's: the slowest that is no slower, else the fastest there
	///   is. Without a rate reported for the desktop, the fastest.
	/// The same at the desktop's size when the mode asks for a rate the desktop isn't at.
	pub fn of(mode: &squirrel_bb::VideoMode, desktop: &Desktop, exclusive: bool) -> Placement {
		let size = (mode.width.max(1) as u32, mode.height.max(1) as u32);
		if mode.fullscreen {
			let asked = (mode.refresh_rate != squirrel_bb::VideoMode::DEFAULT.refresh_rate && mode.refresh_rate > 0)
				.then(|| u32::try_from(mode.refresh_rate.saturating_mul(1000)).unwrap_or(u32::MAX));
			if !exclusive || (size == desktop.size && asked.is_none()) {
				return Placement::Borderless;
			}
			let current = desktop.refresh_millihertz;
			let best = desktop
				.modes
				.iter()
				.enumerate()
				.filter(|(_, m)| (m.width, m.height) == size)
				.min_by_key(|(_, m)| {
					let bits = i64::from(m.bits) != mode.color_bits;
					let refresh = match (asked, current) {
						(Some(asked), _) => (false, m.refresh_millihertz.abs_diff(asked)),
						(None, Some(current)) if m.refresh_millihertz >= current => (false, m.refresh_millihertz - current),
						(None, _) => (true, u32::MAX - m.refresh_millihertz),
					};
					(bits, refresh)
				});
			return match best {
				// The desktop's own mode: nothing to switch.
				Some((_, m)) if size == desktop.size && Some(m.refresh_millihertz) == current => Placement::Borderless,
				Some((i, _)) => Placement::Exclusive(i),
				None => Placement::Borderless,
			};
		}
		if mode.borderless && size == desktop.size {
			return Placement::Borderless;
		}
		Placement::Window {
			decorated: !mode.borderless,
			width: size.0.max(MIN_WINDOW.0),
			height: size.1.max(MIN_WINDOW.1),
		}
	}

	/// Whether the game's screen follows the window's size (a window), rather than
	/// keeping the mode's.
	pub fn follows_window(&self) -> bool {
		matches!(self, Placement::Window { .. })
	}
}

/// Where the frame goes in the window: `(x, y, width, height)`. A screen of the
/// window's size fills it; any other is scaled to fit, its aspect kept, and centred.
pub fn frame_rect(window: (u32, u32), screen: (u32, u32)) -> (u32, u32, u32, u32) {
	let (ww, wh) = (window.0.max(1), window.1.max(1));
	let (sw, sh) = (screen.0.max(1), screen.1.max(1));
	if u64::from(ww) * u64::from(sh) == u64::from(wh) * u64::from(sw) {
		return (0, 0, ww, wh);
	}
	let scale = (f64::from(ww) / f64::from(sw)).min(f64::from(wh) / f64::from(sh));
	let w = ((f64::from(sw) * scale).round() as u32).clamp(1, ww);
	let h = ((f64::from(sh) * scale).round() as u32).clamp(1, wh);
	((ww - w) / 2, (wh - h) / 2, w, h)
}

/// The present mode for VSync on or off, from those the surface offers: on, the
/// display's pace (FIFO, always offered); off, the newest frame without waiting
/// (mailbox, else immediate).
pub fn present_mode(vsync: bool, offered: &[wgpu::PresentMode]) -> wgpu::PresentMode {
	use wgpu::PresentMode::{Fifo, Immediate, Mailbox};
	if vsync {
		return Fifo;
	}
	[Mailbox, Immediate].into_iter().find(|m| offered.contains(m)).unwrap_or(Fifo)
}

#[cfg(test)]
mod tests {
	use super::*;
	use squirrel_bb::VideoMode;

	fn mode(width: u32, height: u32, refresh: u32) -> MonitorMode {
		MonitorMode {
			width,
			height,
			bits: 32,
			refresh_millihertz: refresh * 1000,
		}
	}

	fn desktop(size: (u32, u32), refresh: Option<u32>, modes: &[MonitorMode]) -> Desktop<'_> {
		Desktop {
			size,
			refresh_millihertz: refresh.map(|hz| hz * 1000),
			modes,
		}
	}

	const MODES: [MonitorMode; 6] = [
		MonitorMode { width: 2560, height: 1440, bits: 32, refresh_millihertz: 180_000 },
		MonitorMode { width: 2560, height: 1440, bits: 32, refresh_millihertz: 144_000 },
		MonitorMode { width: 2560, height: 1440, bits: 32, refresh_millihertz: 60_000 },
		MonitorMode { width: 1920, height: 1080, bits: 32, refresh_millihertz: 144_000 },
		MonitorMode { width: 1920, height: 1080, bits: 32, refresh_millihertz: 60_000 },
		MonitorMode { width: 1280, height: 720, bits: 32, refresh_millihertz: 60_000 },
	];

	/// The first start (fullscreen at the desktop's size) switches nothing: a 180 Hz
	/// desktop stays at 180 Hz, where the mode's 60 once took the monitor's 60 Hz mode.
	#[test]
	fn fullscreen_at_the_desktops_size_leaves_the_monitor_as_it_is() {
		let first = VideoMode::first_start(2560, 1440, 32);
		for refresh in [Some(180), Some(144), Some(60), None] {
			let desk = desktop((2560, 1440), refresh, &MODES);
			assert_eq!(Placement::of(&first, &desk, true), Placement::Borderless, "{refresh:?}");
			assert_eq!(Placement::of(&first, &desk, false), Placement::Borderless, "Wayland, {refresh:?}");
		}
		assert!(!Placement::Borderless.follows_window());
	}

	/// Another size takes the monitor's mode of that size, no slower than the desktop
	/// while the monitor has one.
	#[test]
	fn fullscreen_in_another_size_is_no_slower_than_the_desktop() {
		let smaller = VideoMode::first_start(1920, 1080, 32);
		let at = |refresh| Placement::of(&smaller, &desktop((2560, 1440), refresh, &MODES), true);
		assert_eq!(at(Some(144)), Placement::Exclusive(3), "144 Hz, as the desktop");
		assert_eq!(at(Some(120)), Placement::Exclusive(3), "the slowest that is no slower");
		assert_eq!(at(Some(60)), Placement::Exclusive(4), "60 Hz, as the desktop");
		assert_eq!(at(Some(180)), Placement::Exclusive(3), "none as fast: the fastest");
		assert_eq!(at(None), Placement::Exclusive(3), "no rate reported: the fastest");
		assert_eq!(Placement::of(&smaller, &desktop((2560, 1440), Some(144), &MODES), false), Placement::Borderless, "Wayland");
		let odd = VideoMode::first_start(1700, 900, 32);
		assert_eq!(Placement::of(&odd, &desktop((2560, 1440), Some(144), &MODES), true), Placement::Borderless, "no such mode");
		let deep = [mode(1920, 1080, 144), MonitorMode { bits: 24, ..mode(1920, 1080, 144) }, MonitorMode { bits: 24, ..mode(1920, 1080, 60) }];
		let shallow = VideoMode { color_bits: 24, ..smaller };
		assert_eq!(Placement::of(&shallow, &desktop((2560, 1440), Some(144), &deep), true), Placement::Exclusive(1), "the mode's depth first");
	}

	/// A refresh rate the mode asks for (anything but the 60 every mode starts with) is
	/// taken, slower than the desktop or not.
	#[test]
	fn a_refresh_rate_asked_for_is_taken() {
		let desk = desktop((2560, 1440), Some(180), &MODES);
		let asked = |width, height, refresh_rate| VideoMode { refresh_rate, ..VideoMode::first_start(width, height, 32) };
		assert_eq!(Placement::of(&asked(2560, 1440, 144), &desk, true), Placement::Exclusive(1));
		assert_eq!(Placement::of(&asked(2560, 1440, 180), &desk, true), Placement::Borderless, "the desktop's own mode");
		assert_eq!(Placement::of(&asked(2560, 1440, 170), &desk, true), Placement::Borderless, "the closest is the desktop's");
		assert_eq!(Placement::of(&asked(1920, 1080, 75), &desk, true), Placement::Exclusive(4), "the closest");
		assert_eq!(Placement::of(&asked(1920, 1080, 144), &desk, false), Placement::Borderless, "Wayland");
	}

	#[test]
	fn borderless_and_windows() {
		let none = desktop((2560, 1440), None, &[]);
		let base = VideoMode {
			fullscreen: false,
			..VideoMode::first_start(2560, 1440, 32)
		};
		let borderless = VideoMode { borderless: true, ..base };
		assert_eq!(Placement::of(&borderless, &none, true), Placement::Borderless);
		let small = VideoMode {
			width: 1280,
			height: 800,
			..borderless
		};
		let window = Placement::of(&small, &none, true);
		assert_eq!(
			window,
			Placement::Window {
				decorated: false,
				width: 1280,
				height: 800
			}
		);
		assert!(window.follows_window());
		let decorated = Placement::of(&VideoMode { borderless: false, ..small }, &none, true);
		assert!(matches!(decorated, Placement::Window { decorated: true, .. }));
		let tiny = VideoMode {
			width: 800,
			height: 600,
			..small
		};
		assert_eq!(
			Placement::of(&tiny, &none, true),
			Placement::Window {
				decorated: false,
				width: 1024,
				height: 768
			},
			"no smaller than the Options screen's smallest"
		);
	}

	#[test]
	fn the_frame_keeps_its_aspect() {
		assert_eq!(frame_rect((2560, 1440), (2560, 1440)), (0, 0, 2560, 1440));
		assert_eq!(frame_rect((2560, 1440), (1280, 720)), (0, 0, 2560, 1440), "the same aspect fills");
		assert_eq!(frame_rect((2560, 1440), (1280, 1024)), (380, 0, 1800, 1440), "pillarboxed");
		assert_eq!(frame_rect((1280, 1024), (1920, 1080)), (0, 152, 1280, 720), "letterboxed");
	}

	#[test]
	fn vsync_picks_the_present_mode() {
		use wgpu::PresentMode::*;
		assert_eq!(present_mode(true, &[Fifo, Mailbox, Immediate]), Fifo);
		assert_eq!(present_mode(false, &[Fifo, Mailbox, Immediate]), Mailbox);
		assert_eq!(present_mode(false, &[Fifo, Immediate]), Immediate);
		assert_eq!(present_mode(false, &[Fifo]), Fifo);
	}
}

/// The time between the refreshes of the monitor the window is on, if the system says.
pub fn refresh_interval(window: &winit::window::Window) -> Option<std::time::Duration> {
	let millihertz = window.current_monitor()?.refresh_rate_millihertz().filter(|&mhz| mhz > 0)?;
	Some(std::time::Duration::from_secs_f64(1000.0 / f64::from(millihertz)))
}
