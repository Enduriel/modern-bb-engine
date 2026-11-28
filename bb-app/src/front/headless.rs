//! The scripts with their UI's screens headless (see [`super`]).

use bb_engine::harness::{self, GameEngine};
use bb_render::{Gpu, RenderTarget};

use crate::game::{Boot, Start};

pub struct Front {
	engine: GameEngine,
	profiling: Option<crate::script_profile::ScriptProfiling>,
}

impl Front {
	/// No browser: nothing to run (see the page's).
	pub fn pump_due(&self) -> Option<std::time::Instant> {
		None
	}

	pub fn pump(&self) {}

	pub fn set_pump_waker(&self, _waker: Option<super::Waker>) {}

	/// Boot the game as `boot` says, to the main menu or on into a new campaign, its
	/// opening event closed. (No page, so no DevTools.)
	pub fn boot(_gpu: &Gpu, boot: &Boot) -> Result<Front, String> {
		// A live clock behind Time.getExactTime, as the original's: the AI's background
		// work then spreads over frames. The battle camera glides and units hop over
		// time, as the original's.
		let archives = crate::game::archives(boot.data_dir, boot.mods).map_err(|e| e.to_string())?;
		let profiling = crate::script_profile::ScriptProfiling::from_env(&archives);
		let mut engine = harness::open_mounted(boot.data_dir, archives, |c| {
			c.exact_clock = squirrel_bb::ExactClock::Live;
			c.battle_camera = squirrel_bb::BattleCamera::Glides;
			c.battle_motion = squirrel_bb::BattleMotion::Timed;
			c.is_steam_build = boot.store.steam_build;
			c.vanilla_fixes = boot.vanilla_fixes.clone();
		})
		.map_err(|e| e.to_string())?;
		boot.store.attach(&engine);
		// An uncaught script error prints its call stack to stderr and log.html, as the
		// original logs it.
		squirrel_bb::report_script_errors(engine.vm_mut());
		engine.video().set_mode(boot.mode);
		if let Some(settings) = &boot.settings {
			engine.apply_game_settings(settings)?;
		}
		if let Some(dir) = &boot.saves {
			engine.saves().set_directory(dir.clone());
		}
		if boot.sound {
			super::play_on_device(&engine, boot.data_dir, boot.mods);
		}
		harness::boot_menu(&engine)?;
		if let Some((cols, rows)) = boot.world_size {
			harness::set_world_size(&engine, cols, rows)?;
		}
		if let Start::NewCampaign(seed) = &boot.start {
			harness::prepare_new_campaign(&engine, seed)?;
			harness::start_new_campaign(&engine)?;
			// The menu's own Start hides the main menu as the world comes up
			// (main_menu_state.loading_screen_onScreenShown): without that, quitting to it
			// would find it still showing, never show it again, and the world would wait on it.
			engine.run_script("::RootState.get(\"MainMenuState\").hide();", "hide the main menu")?;
			engine.run_script("::World.State.m.MenuStack.popAll(true);", "close the opening event")?;
		}
		// Started: from now on a script error is reported (above) and the game goes on, as
		// the original's (see `squirrel_bb::ScriptErrors`).
		engine.set_script_errors(squirrel_bb::ScriptErrors::GoOn);
		Ok(Front { engine, profiling })
	}

	pub fn engine(&self) -> &GameEngine {
		&self.engine
	}

	/// No page, no update notice (nor check: `Boot::update_check` is the page's).
	pub fn update_notice_shown(&self) -> bool {
		false
	}

	pub fn check_for_update(&mut self) {}

	pub fn choose_in_update_notice(&mut self, _choice: &str) {}

	/// Advance the game by `ms` of real time. It always runs: no page to wait on.
	pub fn step(&mut self, ms: f64) -> Result<bool, String> {
		let engine = &self.engine;
		let step = || -> Result<(), String> {
			engine.frame(ms)?;
			engine.pump_ui()?;
			Ok(())
		};
		match &mut self.profiling {
			Some(profiling) => profiling.step(engine.vm(), step)?,
			None => step()?,
		}
		Ok(true)
	}

	/// Before the scripts run outside a step: no page to hold, so they may.
	pub fn park(&mut self) -> bool {
		true
	}

	/// Run JS in the page: there is none.
	pub fn run_page_script(&mut self, _code: &str) -> Result<(), String> {
		Err("--at-page needs bb built with --features ui".to_string())
	}

	/// Show the FPS display, or hide it: there is no page to show it on.
	pub fn show_fps(&mut self, _shown: bool) -> Result<(), String> {
		Ok(())
	}

	/// Show the frame rate on the FPS display: there is none.
	pub fn set_fps(&mut self, _fps: String) {}

	/// The game discarded a scene: no page to give anything back.
	pub fn discarded(&mut self) {}

	/// The cursor moved to the screen pixel `(x, y)`.
	pub fn cursor(&mut self, x: i64, y: i64) {
		self.engine.ui().set_cursor(x, y, false);
	}

	/// Whether the UI takes button `id`'s press or release: never.
	pub fn button(&mut self, _x: i64, _y: i64, _id: squirrel_bb::enums::Mouse, _down: bool) -> bool {
		false
	}

	/// Whether the UI takes a turn of the wheel: never.
	pub fn wheel(&mut self, _x: i64, _y: i64, _up: bool) -> bool {
		false
	}

	/// The modifier keys held now: there is no page to carry them.
	pub fn set_modifier(&mut self, _modifier: squirrel_bb::enums::KeyModifier) {}

	/// Nothing is painted headless.
	pub fn set_frame_scale(&mut self, _scale: f64) {}


	/// Answer the page's procedural images: there is no page.
	pub fn serve_procedural(&mut self, _compose: impl FnMut(&GameEngine, &str) -> crate::procedural::Procedural) {}

	/// The page's paints: there is no page.
	pub fn paints(&self) -> u64 {
		0
	}

	/// The frames the page rested through: there is no page.
	pub fn page_rested(&self) -> u64 {
		0
	}

	/// Draw the UI over `target`: nothing to draw.
	pub fn draw(&mut self, _gpu: &Gpu, _target: &RenderTarget) {}

	/// No page, so no page texture.
	pub fn layer_bytes(&self) -> u64 {
		0
	}

	/// No page: nothing to report (see the page's).
	pub fn report_memory(&self, _report: &mut squirrel_bb::memory_report::MemoryReport) {}

	/// No page, so no paints copied.
	pub fn copy_stats(&self) -> bb_render::UiCopyStats {
		bb_render::UiCopyStats::default()
	}
}
