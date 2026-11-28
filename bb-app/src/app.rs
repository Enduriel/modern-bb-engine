//! The window: winit's event loop driving the [`Game`] a frame per redraw, with the
//! player's mouse and keys passed on, and each frame presented on the window's surface.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use bb_render::{Gpu, Presenter, RenderTarget, save_png};
use winit::application::ApplicationHandler;
use winit::dpi::PhysicalSize;
use winit::event::{ElementState, MouseButton, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoopProxy};
use winit::keyboard::{KeyCode, ModifiersState, PhysicalKey};
use winit::window::{Window, WindowId};

use bb_app::display::{self, Desktop, Placement};
use bb_app::display_clock::DisplayClock;
use bb_app::front::Key;
use bb_app::game::{Boot, Game, Start, Store};
use bb_app::game_cursor::CursorShow;
use bb_app::memory_snapshot::MemorySnapshots;
use bb_app::memory_snapshot::trigger::{self, Trigger};
use bb_app::mouse_refresh::MouseRefresh;
use bb_app::system_cursor::{self, Cursor, Shower};
use bb_app::steam::SteamStats;
use bb_app::surface_trouble::{Outcome, SurfaceTrouble};
use bb_app::settings::Settings;
use bb_app::wheel::{self, Notches};
use bb_app::pacing::Pacer;
use bb_app::platform::WindowEnd;
use bb_app::{keys, platform, screen_scale};
use squirrel_bb::VideoMode;
use squirrel_bb::enums::{KeyModifier, Mouse};
use squirrel_bb::html_log::{self, Class};

use crate::window_mode::{self, Monitor};

/// What to start, from the command line.
pub struct Options {
	pub data_dir: PathBuf,
	/// The main menu, or a new campaign started at once (`--new-campaign`, `--seed`).
	pub start: Start,
	/// The install's mods mounted (unless `--no-mods`).
	pub mods: bool,
	/// The folder whose `.zip`s are the mods mounted instead of the install's
	/// (`--mods-dir DIR`, for tests and comparisons).
	pub mods_dir: Option<PathBuf>,
	/// Save the frame after this many frames as a PNG and quit (`--shot N PATH`).
	pub shot: Option<(u64, PathBuf)>,
	/// No sound (`--mute`); otherwise it plays on the default output device.
	pub mute: bool,
	/// The world map's columns and rows (`--world-size 280x280`); vanilla's otherwise.
	pub world_size: Option<(i64, i64)>,
	/// Serve Chrome DevTools for the page on localhost at this port (`--devtools PORT`,
	/// with the `ui` feature).
	pub devtools: Option<u16>,
	/// The settings file (`--settings PATH`); the system's place for it otherwise.
	pub settings: Option<PathBuf>,
	/// Squirrel to run after so many frames (`--at FRAMES CODE`).
	pub at: Vec<(u64, String)>,
	/// JS to run in the UI page after so many frames (`--at-page FRAMES JS`).
	pub at_page: Vec<(u64, String)>,
	/// Where saves go: `--saves DIR` from the command line, then the folder
	/// `bb_app::saves` chose; memory without one.
	pub saves: Option<PathBuf>,
	/// Whether the install is Steam's (the scripts' `isSteamBuild()`).
	pub steam_build: bool,
	/// Steam's API, started on a Steam install (see `bb_app::steam`); achievements off
	/// without it.
	pub steam: Option<Rc<SteamStats>>,
	/// Where CEF writes its log (beside log.html, see `main`); without one, in its
	/// temporary profile.
	pub cef_log: Option<PathBuf>,
	/// The FPS display shown from the start (`--fps`); otherwise as the settings say.
	pub fps: bool,
	/// Where memory snapshots go (`bb_app::memory_snapshot`): bb's log folder, or its
	/// own folder when the log is in the original's (`bb_app::logs::folder::Chosen`).
	pub snapshots_dir: Option<PathBuf>,
	/// Memory snapshots take V8's heap snapshot of the page too (`--memory-snapshot-v8`).
	pub memory_snapshot_v8: bool,
}

/// Take the game's window off the screen as the game ends, with the surface drawn to it:
/// the monitor back in the desktop's mode, and the window hidden, destroyed or left as
/// the system needs (`platform::WindowEnd`). Whatever is shown after it (the message box
/// of a start that failed) is then what the player sees.
///
/// Under gamescope's Vulkan layer (`ENABLE_GAMESCOPE_WSI`, on in every game gamescope
/// runs) both are left to the process's end: destroying the surface there also destroys
/// the window's own `wl_surface`, before its role (traced: `wl_surface.destroy` among the
/// swapchain's teardown, then winit's `xdg_toplevel.destroy`), and the window's teardown
/// then crashes on the freed object in libwayland. The window can't go first: the
/// surface must not outlive it.
fn take_down(window: Arc<Window>, surface: wgpu::Surface<'static>) {
	leave_screen(&window);
	if platform::window_end(&window) == WindowEnd::Destroyed {
		drop(surface);
		drop(window);
	} else {
		std::mem::forget(surface);
		std::mem::forget(window);
	}
}

/// The part of [`take_down`] that leaves the window alive: the desktop's mode back, and
/// the window hidden where it can be.
fn leave_screen(window: &Window) {
	window_mode::restore_desktop(window);
	if platform::window_end(window) != WindowEnd::Left {
		window.set_visible(false);
	}
}

/// Before a panic's message box: off the screen with the window, if the panic is on
/// the window's own thread (this one), where the systems take a window's calls, and
/// didn't come from winit. Winit holds a lock on the window's state while it changes it
/// (X11's `shared_state_lock`, the window state on Windows and macOS), which each of
/// these calls takes again: after a panic of its own, one may still be held, and the
/// thread would wait on it for ever, with no box. Winit lets go of them before it calls
/// the game's code, so after any other panic the calls are as safe in the panic hook as
/// anywhere else on this thread. That includes putting the desktop's mode back (on X11
/// a request to the X server, which keeps the game's mode otherwise): nothing after
/// the box would. After a panic in winit the window stays under the box, until the
/// process ends.
fn leave_screen_on_a_crash(window: &Arc<Window>) {
	let (window, thread) = (Arc::downgrade(window), std::thread::current().id());
	bb_app::failure::before_crash_box(move |panic| {
		if std::thread::current().id() == thread && !bb_app::failure::panicked_in(panic, "winit") {
			if let Some(window) = window.upgrade() {
				leave_screen(&window);
			}
		}
	});
}

/// The window and its surface while the game starts on them. A start that fails takes
/// them down as [`Running::close`] does ([`take_down`]; seen when a machine's GPU
/// couldn't paint the UI page).
struct Unfinished(Option<(Arc<Window>, wgpu::Surface<'static>)>);

impl Unfinished {
	fn parts(&self) -> (&Arc<Window>, &wgpu::Surface<'static>) {
		let (window, surface) = self.0.as_ref().expect("the window, until the start is done");
		(window, surface)
	}

	/// The start is done: the running game owns them.
	fn finish(mut self) -> (Arc<Window>, wgpu::Surface<'static>) {
		self.0.take().expect("the window, until the start is done")
	}
}

impl Drop for Unfinished {
	fn drop(&mut self) {
		if let Some((window, surface)) = self.0.take() {
			take_down(window, surface);
		}
	}
}

struct Running {
	window: Arc<Window>,
	/// The game's icon on the window, where it takes more than its attributes.
	_icon: bb_app::icon::Shown,
	surface: wgpu::Surface<'static>,
	config: wgpu::SurfaceConfiguration,
	/// The surface's configure or present failed, and it hasn't been configured since:
	/// each frame configures it again instead of drawing (see `bb_app::surface_trouble`).
	surface_trouble: Option<SurfaceTrouble>,
	/// With `BB_TEST_SURFACE_FAILS=N`, the next N configures ask for an empty surface,
	/// which wgpu refuses as it refused a player's: the window tests' check that the
	/// game rides it out.
	failing_configures: u32,
	gpu: Gpu,
	presenter: Presenter,
	/// The present modes the surface offers.
	present_modes: Vec<wgpu::PresentMode>,
	/// The frame, drawn at the size it shows at, and where in the window it shows.
	target: RenderTarget,
	frame_rect: (u32, u32, u32, u32),
	/// Where the game's screen goes (see `display`), and whether the system has
	/// exclusive fullscreen.
	placement: Placement,
	exclusive: bool,
	/// The monitor's size and refresh rate as the desktop has them: as last seen while
	/// the game didn't have the monitor in a mode of its own (exclusive fullscreen).
	desktop: ((u32, u32), Option<u32>),
	/// The scripts' video mode changes (`setVideoMode`) put on the window so far.
	applied: u64,
	game: Game,
	last_frame: Instant,
	/// The real time each step is given (see `bb_app::display_clock`).
	display_clock: DisplayClock,
	frames: u64,
	/// The last frame showed what the one before it did, so nothing was drawn or
	/// presented (see `bb_app::shown`).
	unchanged: bool,
	/// When frames start (see `bb_app::pacing`).
	pacer: Pacer,
	/// The loop held the coming frame back until it was due (`App::about_to_wait`).
	held_back: bool,
	/// The refresh interval of the monitor the window is on, as the system last
	/// reported it, if it did.
	reported_refresh: Option<Duration>,
	/// When the redraw now awaited was asked for (see `App::about_to_wait`).
	redraw_asked: Option<Instant>,
	/// With `BB_TEST_UNPRESENTED=N`, frame N is drawn but never presented, as a present
	/// that came back out of date: the window tests' check that the game draws on
	/// without the compositor's answer (see `REDRAW_STALLED`).
	unpresented: Option<u64>,
	/// With `BB_TEST_PRESENT_EVERY=N`, two frames in a row of every N are drawn and
	/// presented, changed or not, as a mouse moved now and then does with the game's
	/// cursor; with `K/N`, K of every N (`1/2`: every other frame, as the UI page's paints
	/// landing every other frame): the window tests' check that the game steps at the
	/// display's rate whichever frames are presented.
	present_every: Option<(u64, u64)>,
	/// With `BB_TEST_MOUSE_MOVES=A-B`, frames A to B (not included) each start with the
	/// mouse moved, a pixel or so back and forth near the window's top left corner: the
	/// window tests' stand-in for a player's mouse (a headless gamescope has none).
	test_mouse_moves: Option<(u64, u64)>,
	/// With `BB_TEST_LATE_FRAMES=N:MS`, every Nth frame starts MS milliseconds late (the
	/// window tests' stand-in for a late timer or frame callback, see
	/// `bb_app::display_clock`).
	test_late_frames: Option<(u64, f64)>,
	/// Whether the mouse moved since the last frame presented (see `bb_app::mouse_refresh`).
	mouse_refresh: MouseRefresh,
	/// The system said the window isn't shown (`WindowEvent::Occluded`).
	occluded: bool,
	/// With `BB_INPUT_LOG=1`, the wheel's events and the cursor shown are logged on
	/// stderr, with what macOS says of them.
	input_log: bool,
	/// When the cursor was last logged on a mouse move (`input_log`).
	input_logged: Instant,
	/// With `BB_STATS`, when the renderer's memory is logged next, and the frames since
	/// the last log: how many, and their own time (stepping, drawing, presenting).
	next_stats: Option<Instant>,
	stats_frames: (u32, Duration),
	/// Since the last log, the frames left undrawn because they showed what the last did.
	stats_unchanged: u32,
	/// Since the last log, the frames that showed what the last did but were presented
	/// again, the mouse having moved (see `bb_app::mouse_refresh`).
	stats_re_presented: u32,
	/// The frames the UI page had rested through at the last log.
	stats_rested: u64,
	/// The page's copy stats at the last log.
	stats_copies: bb_render::UiCopyStats,
	/// Since the last log, the frames that drew sprites without their atlas (still
	/// loading), and those sprites.
	stats_waiting: (u32, usize),
	/// The cursor shown over the window, as last set (see `bb_app::game_cursor`).
	shown_cursor: Option<CursorShow>,
	/// The player's choice of the system's cursor for the game's (not
	/// `ui.software_cursor`).
	system_cursor: bool,
	/// The hardware cursors, by name (`<install>/cursors/*.cur`).
	cursors: HashMap<String, Cursor>,
	/// The game's cursor sprites as the system's, by brush and animation frame, made
	/// as they first show.
	sprite_cursors: HashMap<(String, usize), Cursor>,
	/// The display scale the cursors above were made for (they show pixel for pixel).
	cursor_scale: f64,
	/// Shows them over the window.
	cursor_shower: Shower,
	/// The install's data folder (the hardware cursors are beside it).
	data_dir: PathBuf,
	/// The wheel's turn short of a whole notch (see `wheel`).
	wheel: Notches,
	/// The modifier keys held.
	modifiers: ModifiersState,
	/// The engine's code each key held down was pressed as: its release comes as the
	/// same, whatever the layout or NumLock make of it by then.
	keys_down: HashMap<KeyCode, Option<squirrel_bb::enums::Key>>,
	/// Steam's API, whose callbacks run once a frame.
	steam: Option<Rc<SteamStats>>,
	/// With `BB_FRAME_TIMES=PATH`, each frame's time by span goes to that file (see
	/// `bb_render::frame_timing`); with `BB_FRAME_TIMES_GPU=1` too, each frame waits for
	/// the GPU, as the span `gpu`.
	frame_times: Option<FrameTimes>,
	/// The memory snapshots asked for (see `bb_app::memory_snapshot`).
	snapshots: MemorySnapshots,
	/// Keys taken by bb itself (the snapshot's hotkey): their releases are taken too, so
	/// the game sees neither.
	taken_keys: HashSet<KeyCode>,
	/// With `BB_TEST_MEMORY_SNAPSHOT_KEY=N`, frame N starts with the snapshot's hotkey
	/// pressed and released, through the same path as the keyboard's: the window tests'
	/// stand-in for a player's keys (a headless gamescope has no keyboard).
	test_snapshot_key: Option<u64>,
}

/// The per-frame times file (`BB_FRAME_TIMES`).
struct FrameTimes {
	out: std::io::BufWriter<std::fs::File>,
	wait_gpu: bool,
	/// The page's copy stats at the last line.
	copies: bb_render::UiCopyStats,
	/// The real time the frame's step was given (see `bb_app::display_clock`).
	stepped: f64,
}

impl FrameTimes {
	fn from_env() -> Option<FrameTimes> {
		let path = std::env::var_os("BB_FRAME_TIMES").filter(|p| !p.is_empty())?;
		let file = std::fs::File::create(&path).map_err(|e| eprintln!("BB_FRAME_TIMES: {e}")).ok()?;
		bb_render::frame_timing::enable();
		Some(FrameTimes {
			out: std::io::BufWriter::new(file),
			wait_gpu: std::env::var_os("BB_FRAME_TIMES_GPU").is_some_and(|v| v != "0"),
			copies: bb_render::UiCopyStats::default(),
			stepped: 0.0,
		})
	}

	/// One line: the frame's number, the time since the last frame's start, the real
	/// time its step was given (`stepped`, see `bb_app::display_clock`), its own work,
	/// the camera's zoom, the quads drawn, the display's refresh as the frame clock takes
	/// it (see `bb_app::pacing`), then each span, all in milliseconds.
	/// `t` is the engine's real time at the frame, the clock scripts read
	/// (`Time.getRealTimeF`), so a script's log lines can mark phases in the file. Then
	/// the counters, as `name#=N`. Last, what the page's paints cost since the last
	/// line, on the browser's thread (`copies`, the page's stats so far): `page_paints#`,
	/// `page_copy` (the paint callbacks' time: importing, copying and waiting for the
	/// GPU), `page_imports#`, and the reads back (`page_reads#`, `page_read`).
	#[allow(clippy::too_many_arguments)]
	fn write(
		&mut self,
		frame: u64,
		interval: f64,
		work: Duration,
		zoom: f32,
		quads: usize,
		refresh: Duration,
		t: f64,
		copies: bb_render::UiCopyStats,
	) {
		use std::io::Write;
		let ms = |d: Duration| d.as_secs_f64() * 1000.0;
		let mut line = format!(
			"{frame} interval={interval:.3} stepped={:.3} work={:.3} zoom={zoom:.3} quads={quads} refresh={:.3} t={t:.4}",
			self.stepped,
			ms(work),
			ms(refresh)
		);
		for (name, time) in bb_render::frame_timing::take() {
			line.push_str(&format!(" {}={:.3}", name.replace(' ', "_"), ms(time)));
		}
		for (name, n) in bb_render::frame_timing::take_counts() {
			line.push_str(&format!(" {}#={n}", name.replace(' ', "_")));
		}
		let page = copies.since(&self.copies);
		self.copies = copies;
		if page.paints + page.reads + page.failures > 0 {
			line.push_str(&format!(
				" page_paints#={} page_copy={:.3} page_imports#={} page_reads#={} page_read={:.3}",
				page.paints,
				ms(page.copy + page.import),
				page.imports,
				page.reads,
				ms(page.read_time)
			));
		}
		let _ = writeln!(self.out, "{line}");
	}
}

/// The original's hardware cursors: each `<install>/cursors/<name>.cur` (the install
/// is above the data folder), keyed by name, for a display of `scale`.
fn load_cursors(event_loop: &ActiveEventLoop, data_dir: &Path, scale: f64) -> HashMap<String, Cursor> {
	let Some(dir) = data_dir.parent().map(|d| d.join("cursors")) else { return HashMap::new() };
	let Ok(entries) = std::fs::read_dir(&dir) else { return HashMap::new() };
	let mut cursors = HashMap::new();
	for path in entries.flatten().map(|e| e.path()) {
		let Some(name) = path.file_stem().and_then(|s| s.to_str()).map(str::to_string) else { continue };
		let image = std::fs::read(&path).ok().and_then(|b| bb_assets::parse_cursor(&b));
		let Some(image) = image else {
			eprintln!("cursor {}: unreadable", path.display());
			continue;
		};
		match system_cursor::make(event_loop, &image, scale) {
			Ok(cursor) => {
				cursors.insert(name, cursor);
			}
			Err(e) => eprintln!("cursor {}: {e}", path.display()),
		}
	}
	cursors
}

pub struct App {
	options: Options,
	instance: wgpu::Instance,
	running: Option<Running>,
	settings: Settings,
	/// Wakes the loop when the browser wants its work run (macOS; see `about_to_wait`).
	proxy: EventLoopProxy<()>,
	/// The first error, which ends the loop, and whether it came as the game started or
	/// once it ran.
	pub error: Option<(String, bb_app::failure::When)>,
}

impl Drop for App {
	// However the loop ended (see `Running::close`).
	fn drop(&mut self) {
		if let Some(running) = self.running.take() {
			running.close();
		}
	}
}

impl App {
	/// The game as `options` say, with the player's `settings` (from `options.settings`).
	pub fn new(options: Options, settings: Settings, instance: wgpu::Instance, proxy: EventLoopProxy<()>) -> Self {
		App {
			options,
			instance,
			running: None,
			settings,
			proxy,
			error: None,
		}
	}

	fn start(&mut self, event_loop: &ActiveEventLoop) -> Result<Running, String> {
		// The mode the settings keep, or the original's first start: fullscreen at the
		// monitor's size.
		let monitor = Monitor::primary(event_loop);
		let (width, height) = monitor.size;
		let mode = self
			.settings
			.video_mode(VideoMode::first_start(i64::from(width), i64::from(height), 32));
		let exclusive = platform::exclusive_fullscreen(event_loop);
		let placement = Placement::of(&mode, &monitor.desktop(), exclusive);
		let screen = (mode.width.max(1) as u32, mode.height.max(1) as u32);
		let attributes = window_mode::attributes(placement, &monitor, screen);
		squirrel_bb::startup::mark("monitor, settings");
		let window = Arc::new(event_loop.create_window(attributes).map_err(|e| e.to_string())?);
		let surface = self
			.instance
			.create_surface(window.clone())
			.map_err(|e| format!("no surface for the window: {e}"))?;
		// Taken down if the start fails from here on (see `Unfinished`).
		let unfinished = Unfinished(Some((window, surface)));
		let (window, surface) = unfinished.parts();
		leave_screen_on_a_crash(window);
		let icon = bb_app::icon::show(&window, event_loop);
		// Opened with what the front wants if the adapter has it; whether that's enough is
		// the requirements' call, which says what is missing.
		let gpu = Gpu::for_surface_preferring(&self.instance, &surface, bb_app::front::GPU_FEATURES)
			.map_err(|e| bb_app::requirements::unsupported(format!("no GPU could draw to the game's window ({e})")))?;
		eprintln!("GPU: {}", gpu.adapter);
		squirrel_bb::html_log::line(squirrel_bb::html_log::Class::Info, "Renderer", format!("Device: {}", gpu.adapter));
		#[cfg(feature = "ui")]
		bb_app::requirements::check_gpu(&gpu)?;
		let options = &self.options;
		let saves = options.saves.clone();
		let boot = Boot {
			data_dir: &options.data_dir,
			start: options.start.clone(),
			mods: options.mods.then(|| options.mods_dir.as_deref().unwrap_or(&options.data_dir)),
			sound: !options.mute,
			world_size: options.world_size,
			mode,
			settings: Some(self.settings.game_settings()),
			vanilla_fixes: self.settings.vanilla_fixes(),
			devtools: options.devtools,
			saves,
			cef_log: options.cef_log.clone(),
			store: Store {
				steam_build: options.steam_build,
				user_stats: options.steam.clone().map(|s| s as Rc<dyn squirrel_bb::UserStats>),
			},
			update_check: Some(bb_app::update_check::UpdateCheck {
				endpoint: bb_app::update_check::endpoint(),
				settings: self.settings.path().map(Path::to_path_buf),
			}),
	
			display: Some(event_loop.owned_display_handle()),
		};
		let mut game = Game::start(&gpu, &boot)?;
		// The snapshot's signal, once the browser's processes are up (they ignore it).
		if let Err(e) = trigger::listen_for_signal() {
			html_log::engine(Class::Warning, "Memory", &format!("SIGUSR1 won't take memory snapshots: {e}"));
		}
		game.video().set_monitor_modes(Monitor::of_window(&window).resolutions());
		game.draw_world_at_screen_size(screen_scale::IN_POINTS && !self.settings.retina_world());
		if std::env::var_os("BB_TEXTURE_USAGE").is_some_and(|v| v != "0") {
			game.track_texture_usage();
		}
		if let Some(mib) = self.settings.texture_budget_mib() {
			game.set_texture_budget(mib << 20);
		}
		if options.fps || self.settings.show_fps() {
			game.show_fps(true)?;
		}
		let size = window.inner_size();
		let units = if screen_scale::IN_POINTS { "points" } else { "pixels" };
		eprintln!(
			"video: {}x{} {placement:?} on a {}x{} monitor ({units}), the window {}x{} pixels (scale {})",
			mode.width, mode.height, monitor.size.0, monitor.size.1, size.width, size.height, window.scale_factor()
		);
		let capabilities = gpu.surface_capabilities(&surface).ok_or("no surface capabilities")?;
		let format = capabilities
			.formats
			.iter()
			.copied()
			.find(|f| !f.is_srgb())
			.or(capabilities.formats.first().copied())
			.ok_or("the surface offers no format")?;
		let config = wgpu::SurfaceConfiguration {
			usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
			format,
			width: size.width.max(1),
			height: size.height.max(1),
			present_mode: display::present_mode(mode.vsync, &capabilities.present_modes),
			desired_maximum_frame_latency: 2,
			// An opaque window where the compositor allows it (the frame's alpha is
			// written as 1 anyway).
			alpha_mode: if capabilities.alpha_modes.contains(&wgpu::CompositeAlphaMode::Opaque) {
				wgpu::CompositeAlphaMode::Opaque
			} else {
				capabilities.alpha_modes[0]
			},
			view_formats: Vec::new(),
			color_space: wgpu::SurfaceColorSpace::Auto,
		};
		let presenter = Presenter::new(&gpu, format);
		let frame_rect = display::frame_rect((config.width, config.height), game.screen());
		let target = RenderTarget::new(&gpu, frame_rect.2, frame_rect.3);
		let mut pacer = Pacer::new(None, config.present_mode == wgpu::PresentMode::Fifo);
		pacer.trust_reported(platform::reported_refresh_paces());
		pacer.compositor_paces(platform::compositor_paces_redraws(event_loop));
		let cursor_scale = window.scale_factor();
		let cursor_shower = Shower::new(window);
		let (window, surface) = unfinished.finish();
		let mut running = Running {
			window,
			_icon: icon,
			surface,
			config,
			surface_trouble: None,
			failing_configures: std::env::var("BB_TEST_SURFACE_FAILS").ok().and_then(|v| v.parse().ok()).unwrap_or(0),
			gpu,
			presenter,
			present_modes: capabilities.present_modes.clone(),
			target,
			frame_rect,
			placement,
			exclusive,
			desktop: (monitor.size, monitor.refresh_millihertz),
			applied: 0,
			game,
			last_frame: Instant::now(),
			display_clock: DisplayClock::default(),
			frames: 0,
			unchanged: false,
			pacer,
			held_back: false,
			reported_refresh: None,
			redraw_asked: None,
			unpresented: std::env::var("BB_TEST_UNPRESENTED").ok().and_then(|v| v.parse().ok()),
			input_log: std::env::var_os("BB_INPUT_LOG").is_some_and(|v| v != "0"),
			input_logged: Instant::now(),
			present_every: std::env::var("BB_TEST_PRESENT_EVERY").ok().and_then(|v| match v.split_once('/') {
				Some((k, n)) => Some((k.parse().ok()?, n.parse().ok()?)),
				None => Some((2, v.parse().ok()?)),
			}).filter(|&(_, n)| n > 0),
			test_mouse_moves: std::env::var("BB_TEST_MOUSE_MOVES")
				.ok()
				.and_then(|v| v.split_once('-').and_then(|(a, b)| Some((a.parse().ok()?, b.parse().ok()?)))),
			test_late_frames: std::env::var("BB_TEST_LATE_FRAMES")
				.ok()
				.and_then(|v| v.split_once(':').and_then(|(n, ms)| Some((n.parse().ok()?, ms.parse().ok()?))))
				.filter(|&(n, _)| n > 0),
			mouse_refresh: MouseRefresh::default(),
			occluded: false,
			next_stats: std::env::var_os("BB_STATS").is_some_and(|v| v != "0").then(Instant::now),
			stats_frames: (0, Duration::ZERO),
			stats_unchanged: 0,
			stats_re_presented: 0,
			stats_rested: 0,
			stats_copies: bb_render::UiCopyStats::default(),
			stats_waiting: (0, 0),
			shown_cursor: None,
			system_cursor: !self.settings.software_cursor(),
			cursors: load_cursors(event_loop, &self.options.data_dir, cursor_scale),
			sprite_cursors: HashMap::new(),
			cursor_scale,
			cursor_shower,
			data_dir: self.options.data_dir.clone(),
			wheel: Notches::default(),
			modifiers: ModifiersState::empty(),
			keys_down: HashMap::new(),
			steam: self.options.steam.clone(),
			frame_times: FrameTimes::from_env(),
			snapshots: MemorySnapshots::new(self.options.snapshots_dir.clone(), self.options.memory_snapshot_v8),
			taken_keys: HashSet::new(),
			test_snapshot_key: std::env::var("BB_TEST_MEMORY_SNAPSHOT_KEY").ok().and_then(|v| v.parse().ok()),
		};
		running.configure();
		running.resize(size);
		running.follow_monitor_refresh();
		// The browser's work runs on this thread on macOS: wake the loop when it's due
		// sooner than the loop would wake anyway (`about_to_wait`).
		let proxy = std::sync::Mutex::new(self.proxy.clone());
		running.game.front().set_pump_waker(Some(std::sync::Arc::new(move || {
			let _ = proxy.lock().unwrap_or_else(|e| e.into_inner()).send_event(());
		})));
		Ok(running)
	}

	/// Stop with `error`: one as the game starts (`start`, before it runs) or once it runs.
	fn fail(&mut self, event_loop: &ActiveEventLoop, error: String) {
		let when = if self.running.is_some() { bb_app::failure::When::Running } else { bb_app::failure::When::Starting };
		self.error.get_or_insert((error, when));
		self.quit(event_loop, "an error ended the game");
	}

	/// Leave the loop, saying `why` in the log (a session that ends without such a line
	/// didn't quit: it crashed or was killed).
	fn quit(&mut self, event_loop: &ActiveEventLoop, why: &str) {
		html_log::engine(Class::Info, "Core", &format!("Quitting: {why}"));
		if let Some(running) = self.running.take() {
			running.close();
		}
		event_loop.exit();
	}
}

impl Running {
	/// Take it down at exit: the game goes first, then what it drew with, then the window
	/// and the surface drawn to it ([`take_down`]).
	fn close(self) {
		if let Some(usage) = self.game.texture_usage() {
			report_usage(&usage, &self.game.renderer_memory());
		}
		let Running { window, surface, game, presenter, target, gpu, _icon: icon, .. } = self;
		drop(game);
		drop((presenter, target, icon));
		take_down(window, surface);
		drop(gpu);
	}

	/// Pace undrawn frames no faster than the refresh of the monitor the window is on,
	/// where the system reports it (on Wayland, not before the window has shown on one).
	fn follow_monitor_refresh(&mut self) {
		let reported = display::refresh_interval(&self.window);
		if reported != self.reported_refresh {
			let ms = |r: Duration| format!("{:.2} ms", r.as_secs_f64() * 1000.0);
			eprintln!("display: the monitor's refresh {}", reported.map_or("not reported".into(), ms));
			self.reported_refresh = reported;
			self.pacer.set_reported(reported);
		}
	}

	/// Window pixels per pixel of the game's screen where the screen follows the window
	/// (see `bb_app::screen_scale`): the backing factor on macOS, 1 elsewhere.
	fn screen_scale(&self) -> f64 {
		screen_scale::of(self.window.scale_factor())
	}

	/// Window pixels to the game's screen pixels.
	fn to_screen(&self, x: f64, y: f64) -> (i64, i64) {
		let (w, h) = self.game.screen();
		let (left, top, width, height) = self.frame_rect;
		let sx = f64::from(w) / f64::from(width.max(1));
		let sy = f64::from(h) / f64::from(height.max(1));
		(((x - f64::from(left)) * sx) as i64, ((y - f64::from(top)) * sy) as i64)
	}

	/// The window is `size` (pixels) now; in a window, the game's screen is too, in its
	/// own units (points on macOS).
	fn resize(&mut self, size: PhysicalSize<u32>) {
		if size.width == 0 || size.height == 0 {
			return;
		}
		self.config.width = size.width;
		self.config.height = size.height;
		self.configure();
		if self.placement.follows_window() {
			let (width, height) = screen_scale::to_screen((size.width, size.height), self.screen_scale());
			self.game.video().set_screen_size(i64::from(width), i64::from(height));
		}
	}

	/// Configure the surface as `config` says. The new surface shows nothing yet. A
	/// failure doesn't end the game: the frames configure it again until it takes (see
	/// `bb_app::surface_trouble`).
	fn configure(&mut self) {
		let mut config = self.config.clone();
		if self.failing_configures > 0 {
			self.failing_configures -= 1;
			config.width = 0;
		}
		let error = self.gpu.configure_surface(&self.surface, &config);
		self.game.forget_shown();
		let now = Instant::now();
		let outcome = match error {
			Some(e) => SurfaceTrouble::failed(&mut self.surface_trouble, "configure", &error_text(&e), now),
			None => SurfaceTrouble::configured(&mut self.surface_trouble, now),
		};
		log_surface(outcome);
	}

	/// Put the scripts' video mode on the window when they set one (`setVideoMode`), and
	/// keep what they ask to keep (`Settings.save`) in `settings`.
	fn follow_video(&mut self, settings: &mut Settings) {
		let video = self.game.video();
		if let Some(saved) = video.take_save() {
			if let Err(e) = settings.keep(&saved) {
				eprintln!("settings: {e}");
			}
		}
		let changes = video.changes();
		if changes == self.applied {
			return;
		}
		self.applied = changes;
		let mode = video.mode();
		let monitor = Monitor::of_window(&self.window);
		if !matches!(self.placement, Placement::Exclusive(_)) {
			self.desktop = (monitor.size, monitor.refresh_millihertz);
		}
		let desktop = Desktop {
			size: self.desktop.0,
			refresh_millihertz: self.desktop.1,
			modes: &monitor.modes,
		};
		let placement = Placement::of(&mode, &desktop, self.exclusive);
		if placement != self.placement {
			eprintln!("video: {}x{} {placement:?}", mode.width, mode.height);
			self.placement = placement;
			let screen = (mode.width.max(1) as u32, mode.height.max(1) as u32);
			if let Some(size) = window_mode::apply(&self.window, placement, &monitor, screen) {
				self.resize(size);
			}
		}
		let present_mode = display::present_mode(mode.vsync, &self.present_modes);
		if present_mode != self.config.present_mode {
			self.config.present_mode = present_mode;
			self.configure();
			self.pacer.set_display_paced(present_mode == wgpu::PresentMode::Fifo);
		}
	}

	/// The frame cap's interval, with the frame rate limited.
	fn frame_cap(&self) -> Option<Duration> {
		let mode = self.game.video().mode();
		(mode.limit_frame_rate && mode.frame_cap > 0).then(|| Duration::from_secs_f64(1.0 / mode.frame_cap as f64))
	}

	/// When the next frame may start: a refresh of the display after the last, on the
	/// frame clock, or the frame cap's interval (see `bb_app::pacing`); `None`: at once.
	fn next_frame_at(&self) -> Option<Instant> {
		self.pacer.due(self.frame_cap())
	}

	/// The frame that started at `at` is on the frame clock, presented or not.
	fn paced(&mut self, at: Instant, presented: bool) {
		let waited = std::mem::take(&mut self.held_back);
		self.pacer.frame(at, presented, waited, self.frame_cap());
	}

	/// Show the cursor the game wants over the window (see `bb_app::game_cursor`): the
	/// system's hidden while the game draws its own, or none shows; otherwise the
	/// sprite's frame, or the original's `cursors/<name>.cur` (a name without one keeps
	/// the last, as the original's). Set only when it changes: an animated cursor's
	/// frames change on the game's virtual time, checked every frame.
	fn follow_cursor(&mut self, event_loop: &ActiveEventLoop) {
		// The pictures show pixel for pixel: made anew for a display of another scale.
		let scale = self.window.scale_factor();
		if scale != self.cursor_scale {
			self.cursor_scale = scale;
			self.cursors = load_cursors(event_loop, &self.data_dir, scale);
			self.sprite_cursors.clear();
			self.shown_cursor = None;
		}
		self.game.use_system_cursor(self.system_cursor);
		let show = self.game.cursor_show();
		if self.shown_cursor.as_ref() == Some(&show) {
			return;
		}
		let cursor = match &show {
			// A name without a file keeps the last cursor.
			CursorShow::File(name) => match self.cursors.get(name) {
				Some(cursor) => Some(cursor.clone()),
				None => return,
			},
			CursorShow::Sprite { brush, frame } => {
				let key = (brush.clone(), *frame);
				if !self.sprite_cursors.contains_key(&key) {
					for (i, image) in self.game.cursor_pictures(brush).iter().flat_map(|p| p.iter()).enumerate() {
						match system_cursor::make(event_loop, image, scale) {
							Ok(cursor) => {
								self.sprite_cursors.insert((brush.clone(), i), cursor);
							}
							Err(e) => eprintln!("cursor {brush} frame {i}: {e}"),
						}
					}
				}
				self.sprite_cursors.get(&key).cloned()
			}
			CursorShow::Drawn | CursorShow::Hidden => None,
		};
		self.cursor_shower.show(&self.window, cursor.as_ref());
		if self.input_log {
			eprintln!("input: cursor {show:?}: {}", system_cursor::describe(cursor.as_ref()));
		}
		self.shown_cursor = Some(show);
	}

	/// Keep the cursor shown over the window (see `system_cursor::Shower::keep`), on
	/// `why`; logged when something else had replaced it (`BB_INPUT_LOG`).
	fn keep_cursor(&self, why: &str) {
		if self.cursor_shower.keep() && self.input_log {
			eprintln!("input: the cursor set again on {why}: something had replaced it");
		}
	}

	/// One frame: step the game by the real time since the last, draw, present.
	/// Returns the frame count.
	fn frame(&mut self, event_loop: &ActiveEventLoop) -> Result<u64, String> {
		if let Some((_, ms)) = self.test_late_frames.filter(|&(n, _)| self.frames % n == n - 1) {
			std::thread::sleep(Duration::from_secs_f64(ms / 1000.0));
		}
		let now = Instant::now();
		let ms = now.duration_since(self.last_frame).as_secs_f64() * 1000.0;
		self.last_frame = now;
		if let Some(steam) = &self.steam {
			let _span = bb_render::frame_timing::span("steam");
			steam.run_callbacks();
		}
		if self.test_snapshot_key == Some(self.frames) {
			let ctrl_shift = ModifiersState::CONTROL | ModifiersState::SHIFT;
			self.snapshot_key(KeyCode::F11, ctrl_shift, true, false);
			self.snapshot_key(KeyCode::F11, ctrl_shift, false, false);
		}
		if self.test_mouse_moves.is_some_and(|(from, to)| (from..to).contains(&self.frames)) {
			let x = 8.0 + (self.frames % 3) as f64;
			self.mouse_at(x, 8.0)?;
		}
		// Whole refreshes of the display while it paces the frames, so a frame that
		// started late (and the next, early) moves things as far as the display shows.
		let refresh = self.pacer.display_refresh(self.frame_cap()).map(|r| r.as_secs_f64() * 1000.0);
		let stepped = self.display_clock.step(ms, refresh);
		if let Some(times) = &mut self.frame_times {
			times.stepped = stepped;
		}
		self.game.step(stepped)?;
		// Beside `stats`' log, what the renderer holds (every 5 s, with `BB_STATS`).
		if self.next_stats.is_some_and(|at| now >= at) {
			let frame = self.target.bytes() as f64 / (1024.0 * 1024.0);
			let allocator = self.gpu.allocator_use().map_or(String::new(), |(used, reserved)| {
				format!("; wgpu's allocator {:.1} MiB in {:.1} MiB of blocks", used as f64 / 1048576.0, reserved as f64 / 1048576.0)
			});
			eprintln!("renderer: {}; the frame {frame:.1} MiB{allocator}", self.game.renderer_memory());
			let (frames, work) = std::mem::take(&mut self.stats_frames);
			if frames > 0 {
				let ms = work.as_secs_f64() * 1000.0 / f64::from(frames);
				let (waited, sprites) = std::mem::take(&mut self.stats_waiting);
				let unchanged = std::mem::take(&mut self.stats_unchanged);
				let re_presented = std::mem::take(&mut self.stats_re_presented);
				let rested_now = self.game.front().page_rested();
				let rested = rested_now - std::mem::replace(&mut self.stats_rested, rested_now);
				eprintln!(
					"frames: {frames}, {ms:.2} ms of work each (stepping, drawing, presenting); \
					{unchanged} showed what the last did (not drawn); \
					{re_presented} showed it but were presented again, the mouse moving; \
					{waited} drew without {sprites} sprites whose frame or atlas was still loading; \
					the UI page rested through {rested}"
				);
			}
			let copies = self.game.front().copy_stats();
			let page = copies.since(&std::mem::replace(&mut self.stats_copies, copies));
			if page.paints > 0 || page.reads > 0 {
				let each = |time: Duration, n: u64| time.as_secs_f64() * 1000.0 / n.max(1) as f64;
				eprintln!(
					"page: {} paints, {:.2} ms each in the paint callback (copying, waiting for the GPU), {} opened; \
					{} reads back, {:.2} ms each",
					page.paints,
					each(page.copy + page.import, page.paints),
					page.imports,
					page.reads,
					each(page.read_time, page.reads)
				);
			}
			self.next_stats = Some(now + Duration::from_secs(5));
		}
		let cursor_span = bb_render::frame_timing::span("follow cursor");
		self.follow_cursor(event_loop);
		drop(cursor_span);
		// The frame at the size it shows at in the window, the drawn cursor at the
		// screen's scale.
		self.frame_rect = display::frame_rect((self.config.width, self.config.height), self.game.screen());
		self.game.set_cursor_scale(self.screen_scale() as f32);
		let (_, _, width, height) = self.frame_rect;
		if (self.target.width, self.target.height) != (width, height) {
			self.target = RenderTarget::new(&self.gpu, width, height);
		}
		// A frame that would show just what the last did is neither drawn nor presented:
		// the last stays up, and the next frame comes a refresh of the display after it
		// (`pacing`), which is measured from presented frames: until it is, all are.
		// The test's unpresented frame is drawn whatever it shows (under load, the frames
		// around it have all been unchanged).
		if self.pacer.measuring()
			|| self.present_every.is_some_and(|(k, n)| self.frames % n < k)
			|| self.unpresented == Some(self.frames)
		{
			self.game.forget_shown();
		}
		let drawn = self.game.draw_if_changed(&self.gpu, &self.target);
		// Unless the mouse moved over the window: then the last frame is presented again,
		// so a variable-refresh display refreshes, and the system's cursor moves, as the
		// mouse does (see `bb_app::mouse_refresh`).
		let re_present = drawn.is_none() && self.mouse_refresh.take(self.shown_cursor.as_ref(), self.occluded);
		let after_presented = !self.unchanged;
		self.unchanged = drawn.is_none() && !re_present;
		let drawn = match drawn {
			Some(drawn) => drawn,
			None if re_present => {
				bb_render::frame_timing::count("re-presented", 1);
				if self.next_stats.is_some() {
					self.stats_re_presented += 1;
				}
				bb_render::FrameStats::default()
			}
			None => {
				self.paced(now, false);
				if let Some(times) = &mut self.frame_times {
					let t = self.game.real_seconds();
					times.write(self.frames, ms, now.elapsed(), self.game.world_zoom(), 0, self.pacer.refresh(), t, self.game.front().copy_stats());
				}
				if self.next_stats.is_some() {
					self.stats_frames.0 += 1;
					self.stats_frames.1 += now.elapsed();
					self.stats_unchanged += 1;
				}
				self.frames += 1;
				return Ok(self.frames);
			}
		};
		if drawn.waiting > 0 {
			self.stats_waiting.0 += 1;
			self.stats_waiting.1 += drawn.waiting;
		}
		// A surface the system refused: configured again instead of drawn to, until it
		// takes or the game gives up on it.
		if let Some(trouble) = &self.surface_trouble {
			if let Some(error) = trouble.given_up(Instant::now()) {
				return Err(error);
			}
			self.configure();
			if self.surface_trouble.is_some() {
				self.paced(now, false);
				return Ok(self.frames);
			}
		}
		let acquire_span = bb_render::frame_timing::span("acquire");
		let acquired = self.surface.get_current_texture();
		drop(acquire_span);
		let texture = match acquired {
			wgpu::CurrentSurfaceTexture::Success(t) | wgpu::CurrentSurfaceTexture::Suboptimal(t) => t,
			wgpu::CurrentSurfaceTexture::Outdated | wgpu::CurrentSurfaceTexture::Lost => {
				self.configure();
				self.paced(now, false);
				return Ok(self.frames);
			}
			_ => {
				self.game.forget_shown();
				self.paced(now, false);
				return Ok(self.frames);
			}
		};
		let view = texture.texture.create_view(&wgpu::TextureViewDescriptor::default());
		let present_span = bb_render::frame_timing::span("present");
		let blit_span = bb_render::frame_timing::span("present blit");
		self.presenter.draw(&self.gpu, &self.target, &view, self.frame_rect);
		drop(blit_span);
		self.window.pre_present_notify();
		if self.unpresented == Some(self.frames) {
			eprintln!("frame {} not presented (BB_TEST_UNPRESENTED)", self.frames);
			drop(texture);
		} else {
			let ((), error) = self.gpu.catching_errors(|| self.gpu.queue.present(texture));
			if let Some(e) = error {
				self.game.forget_shown();
				log_surface(SurfaceTrouble::failed(&mut self.surface_trouble, "present", &error_text(&e), Instant::now()));
			} else {
				self.game.presented();
				self.mouse_refresh.presented();
			}
		}
		drop(present_span);
		if !after_presented {
			// The window may have moved to another monitor while nothing was presented.
			self.follow_monitor_refresh();
		}
		self.paced(now, true);
		if let Some(times) = &mut self.frame_times {
			if times.wait_gpu {
				let _span = bb_render::frame_timing::span("gpu");
				let _ = self.gpu.device.poll(wgpu::PollType::wait_indefinitely());
			}
			// Each pass's GPU time (`BB_GPU_TIMES`), waiting for the frame's work.
			self.gpu.take_pass_times(|name, time| bb_render::frame_timing::add(name, time));
			let zoom = self.game.world_zoom();
			let t = self.game.real_seconds();
			times.write(self.frames, ms, now.elapsed(), zoom, drawn.quads, self.pacer.refresh(), t, self.game.front().copy_stats());
		}
		if self.next_stats.is_some() {
			self.stats_frames.0 += 1;
			self.stats_frames.1 += now.elapsed();
		}
		self.frames += 1;
		Ok(self.frames)
	}

	/// The snapshot's hotkey (`bb_app::memory_snapshot::trigger`): bb takes it, its
	/// release too, and the game sees neither. Whether `code` (going `down` or up, with
	/// `modifiers` held) was it.
	fn snapshot_key(&mut self, code: KeyCode, modifiers: ModifiersState, down: bool, repeat: bool) -> bool {
		if down && trigger::is_hotkey(code, modifiers) {
			if !repeat {
				self.snapshots.ask(Trigger::Hotkey);
			}
			self.taken_keys.insert(code);
			return true;
		}
		!down && self.taken_keys.remove(&code)
	}

	/// The mouse moved to `x`, `y` in the window's pixels.
	fn mouse_at(&mut self, x: f64, y: f64) -> Result<(), String> {
		self.keep_cursor("a move");
		self.mouse_refresh.moved();
		let (x, y) = self.to_screen(x, y);
		if self.input_log && self.input_logged.elapsed() >= Duration::from_secs(1) {
			self.input_logged = Instant::now();
			eprintln!("input: mouse at {x},{y}: {}", system_cursor::describe(None));
		}
		self.game.mouse_moved(x, y)
	}

	fn event(&mut self, event: &WindowEvent) -> Result<(), String> {
		match event {
			WindowEvent::CursorMoved { position, .. } => self.mouse_at(position.x, position.y),
			WindowEvent::Occluded(occluded) => {
				self.occluded = *occluded;
				Ok(())
			}
			WindowEvent::MouseInput { state, button, .. } => {
				let id = match button {
					MouseButton::Left => Mouse::LeftButton,
					MouseButton::Right => Mouse::RightButton,
					MouseButton::Middle => Mouse::MiddleButton,
					MouseButton::Back => Mouse::ExtraButton1,
					MouseButton::Forward => Mouse::ExtraButton2,
					MouseButton::Other(_) => return Ok(()),
				};
				self.game.mouse_button(id, *state == ElementState::Pressed)
			}
			// Whole notches, each to the UI or the states (see `wheel`).
			WindowEvent::MouseWheel { delta, .. } => {
				let turn = wheel::notches(delta, self.window.scale_factor(), wheel::pixels_per_notch());
				let turned = self.wheel.add(turn);
				if self.input_log {
					eprintln!("input: wheel {delta:?} ({}): {turn:.3} notches, {turned} whole", wheel::describe_event());
				}
				for _ in 0..turned.unsigned_abs() {
					self.game.wheel(turned > 0)?;
				}
				Ok(())
			}
			// The original does nothing as the pointer leaves the window (SFML's
			// MouseLeft, ignored by its event loop at `0x5b5780`, disassembled):
			// the page keeps the pointer where it last was, and its hover.
			WindowEvent::CursorLeft { .. } => Ok(()),
			// Another app's cursor may show as the pointer comes back (see
			// `system_cursor::Shower::keep`).
			WindowEvent::CursorEntered { .. } => {
				self.keep_cursor("the pointer entering");
				Ok(())
			}
			WindowEvent::ModifiersChanged(m) => {
				self.modifiers = m.state();
				self.game.set_modifier(keys::modifier(m.state()));
				Ok(())
			}
			// The window got the keyboard or lost it: the key queue forgets its keys
			// without releasing any, and takes none in meanwhile, as the original's main
			// loop does (`squirrel_bb::key_queue`). So Alt+Tab leaves no Alt held.
			WindowEvent::Focused(focused) => {
				if *focused {
					self.keep_cursor("the window's focus");
				}
				self.game.keyboard_focus(*focused);
				Ok(())
			}
			// The keys winit makes up as the window gains or loses the keyboard (on X11
			// and Windows) are left out. The original gets none (SFML on Windows): a key
			// still down as the window gets the keyboard back comes again with the
			// system's next repeat.
			WindowEvent::KeyboardInput { is_synthetic: true, .. } => Ok(()),
			WindowEvent::KeyboardInput { event, .. } => {
				let PhysicalKey::Code(code) = event.physical_key else { return Ok(()) };
				let down = event.state == ElementState::Pressed;
				if self.snapshot_key(code, self.modifiers, down, event.repeat) {
					return Ok(());
				}
				let engine = if down {
					let engine = keys::code_for(code, &event.logical_key);
					self.keys_down.insert(code, engine);
					engine
				} else {
					self.keys_down
						.remove(&code)
						.unwrap_or_else(|| keys::code_for(code, &event.logical_key))
				};
				// A modifier key's own event carries the mask as it is after it, as the
				// original reads the keys held as it queues one (`0x5b6790`): Ctrl's press
				// has Ctrl, its release not (probed). winit may report the change after it.
				if let Some(held) = engine.and_then(KeyModifier::of_key) {
					self.game.set_modifier(keys::modifier(self.modifiers).with(held, down));
				}
				// The FPS display's key; the game gets it too, as any other (nothing in
				// vanilla or the mods surveyed binds it).
				if down && !event.repeat && keys::toggles_fps(code, self.modifiers) {
					let shown = !self.game.fps_shown();
					self.game.show_fps(shown)?;
				}
				self.game.key(&Key {
					engine,
					text: if down { event.text.as_ref().map(|t| t.to_string()) } else { None },
					down,
					repeat: event.repeat,
				})
			}
			_ => Ok(()),
		}
	}
}

/// How long a redraw asked for may take to come before the frame is drawn without it.
/// On Wayland, winit holds a redraw back until the compositor answers the last frame's
/// callback (asked for by `pre_present_notify`). The compositor may never answer it: it
/// needn't while the window isn't shown (the protocol's own words), and it can't when
/// the present didn't reach it (a present that came back out of date, which wgpu drops
/// silently, commits nothing). Without this the game stood still for good: its scripts,
/// its page and its quit (seen as "bb didn't exit" in the window tests, the main thread
/// idle in winit's poll). The frame drawn then commits the surface, which carries the
/// callback still asked for, and the compositor's pace takes over again. Well above a
/// refresh interval (16.7 ms at 60 Hz, 33 at 30), so a paced window never sees it.
const REDRAW_STALLED: Duration = Duration::from_millis(100);

impl App {
	/// The frame for a redraw: step, draw and present it, run the scripts due at it, put
	/// the scripts' video mode on the window, and quit when the game's over or the shot
	/// is taken.
	fn redraw(&mut self, event_loop: &ActiveEventLoop) {
		let Some(running) = self.running.as_mut() else { return };
		running.redraw_asked = None;
		let result = running
			.frame(event_loop)
			.and_then(|frames| {
				for (_, code) in self.options.at.iter().filter(|(at, _)| *at == frames) {
					running.game.run_script(code)?;
				}
				for (_, code) in self.options.at_page.iter().filter(|(at, _)| *at == frames) {
					running.game.run_page_script(code)?;
				}
				running.follow_video(&mut self.settings);
				running.snapshots.poll(&running.game, &running.gpu, running.target.bytes(), frames);
				Ok(frames)
			})
			.and_then(|frames| match &self.options.shot {
				// The scripts finished their last state (the main menu's Quit, or Escape
				// there): the game is over, as the original's.
				_ if running.game.quit() => Ok(Some("the game's scripts ended (the main menu's Quit)")),
				Some((after, path)) if frames >= *after => {
					let image = running.target.read(&running.gpu)?;
					save_png(path.to_string_lossy().as_ref(), &image)?;
					eprintln!("wrote {}", path.display());
					Ok(Some("the screenshot was taken (--shot)"))
				}
				_ => Ok(None),
			});
		match result {
			Ok(Some(why)) => self.quit(event_loop, why),
			Ok(None) => {}
			Err(e) => self.fail(event_loop, e),
		}
	}
}

impl ApplicationHandler for App {
	fn resumed(&mut self, event_loop: &ActiveEventLoop) {
		if self.running.is_some() {
			return;
		}
		// Wait, not Poll: a frame is drawn per redraw, and each frame requests the next
		// (`about_to_wait`). Where the compositor paces redraws (Wayland's frame callbacks),
		// Poll would spin the thread between them.
		event_loop.set_control_flow(ControlFlow::Wait);
		match self.start(event_loop) {
			Ok(running) => self.running = Some(running),
			Err(e) => self.fail(event_loop, e),
		}
	}

	fn window_event(&mut self, event_loop: &ActiveEventLoop, _id: WindowId, event: WindowEvent) {
		let Some(running) = self.running.as_mut() else { return };
		// Whether to quit now.
		let result = match &event {
			WindowEvent::CloseRequested => Ok(true),
			WindowEvent::Resized(size) => {
				running.resize(*size);
				Ok(false)
			}
			// What the system shows of the window may be gone: draw it again. It may be on
			// another monitor, with another refresh.
			WindowEvent::Occluded(false) => {
				running.occluded = false;
				running.game.forget_shown();
				running.follow_monitor_refresh();
				Ok(false)
			}
			// On another monitor, of another scale: the same as above, and the Options
			// screen lists that monitor's resolutions (on macOS in its points). The window
			// keeps its size in points (winit's suggestion), and its resize follows: the
			// game's screen stays the same size there, drawn at the new scale's pixels
			// (see `bb_app::screen_scale`); the cursors are made anew for it
			// (`follow_cursor`).
			WindowEvent::ScaleFactorChanged { scale_factor, .. } => {
				eprintln!("display: the window's scale is {scale_factor} now");
				running.game.forget_shown();
				running.follow_monitor_refresh();
				running.game.video().set_monitor_modes(Monitor::of_window(&running.window).resolutions());
				Ok(false)
			}
			WindowEvent::RedrawRequested => return self.redraw(event_loop),
			other => running.event(other).map(|()| false),
		};
		match result {
			Ok(true) => self.quit(event_loop, "the window was closed"),
			Ok(false) => {}
			Err(e) => self.fail(event_loop, e),
		}
	}

	fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
		let Some(running) = &mut self.running else { return };
		// The browser's work, when it asked for it (macOS: this thread is its UI thread),
		// and the wait no later than its next.
		running.game.front().pump();
		let pump_due = running.game.front().pump_due();
		let now = Instant::now();
		match running.next_frame_at() {
			Some(at) if now < at => {
				running.held_back = true;
				event_loop.set_control_flow(ControlFlow::WaitUntil(pump_due.map_or(at, |due| due.min(at))));
			}
			_ => {
				let asked = *running.redraw_asked.get_or_insert(now);
				if now >= asked + REDRAW_STALLED {
					// The compositor never answered (see `REDRAW_STALLED`).
					self.redraw(event_loop);
					if let Some(running) = &mut self.running {
						let asked = Instant::now();
						running.redraw_asked = Some(asked);
						event_loop.set_control_flow(ControlFlow::WaitUntil(asked + REDRAW_STALLED));
						running.window.request_redraw();
					}
				} else {
					let stalled = asked + REDRAW_STALLED;
					event_loop.set_control_flow(ControlFlow::WaitUntil(pump_due.map_or(stalled, |due| due.min(stalled))));
					running.window.request_redraw();
				}
			}
		}
	}
}

/// A wgpu error on one line (its text lists its causes on lines of their own).
fn error_text(error: &wgpu::Error) -> String {
	error.to_string().split_whitespace().collect::<Vec<_>>().join(" ")
}

/// The surface's trouble starting or ending, in log.html and on stderr.
fn log_surface(outcome: Outcome) {
	match outcome {
		Outcome::Fine => {}
		Outcome::Warn(line) => html_log::engine(Class::Warning, "Renderer", &line),
		Outcome::Recovered(line) => html_log::engine(Class::Info, "Renderer", &line),
	}
}

/// With `BB_TEXTURE_USAGE=1`, at the end: how much of each atlas the session drew (in
/// RGBA8 bytes, without mips) and whether its mips were sampled, and the atlases loaded
/// but never drawn (for the texture residency design).
fn report_usage(usage: &[bb_render::AtlasUse], memory: &bb_render::RendererMemory) {
	let mib = |bytes: u64| bytes as f64 / (1024.0 * 1024.0);
	let (mut drawn, mut whole) = (0, 0);
	for atlas in usage {
		let full = u64::from(atlas.width) * u64::from(atlas.height) * 4;
		let part = atlas.drawn_texels * 4;
		drawn += part;
		whole += full;
		eprintln!(
			"texture usage: {} {}x{}: {:.1}% drawn, {:.1} of {:.1} MiB, mips {}",
			atlas.path,
			atlas.width,
			atlas.height,
			part as f64 * 100.0 / full as f64,
			mib(part),
			mib(full),
			if atlas.mips { "sampled" } else { "never sampled" }
		);
	}
	for texture in memory.textures.iter().filter(|t| !usage.iter().any(|a| a.path == t.path)) {
		// The water and the fog of war are drawn by passes of their own, tiled, the whole
		// picture; the fonts' and others' quads would have counted.
		let how = if ["gfx/water.png", "gfx/fow.png"].contains(&texture.path.as_str()) {
			"drawn whole by its own pass"
		} else {
			"loaded, never drawn"
		};
		eprintln!("texture usage: {} {}x{}: {how} ({:.1} MiB)", texture.path, texture.width, texture.height, mib(texture.bytes));
	}
	eprintln!("texture usage: in all {:.1} of {:.1} MiB drawn (RGBA8, without mips)", mib(drawn), mib(whole));
}
