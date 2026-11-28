//! The hex the battle draws on the tile under the player's mouse (the original's, see
//! `squirrel_bb::Engine::tactical_scene`), through `bb`'s own input and drawing: the
//! pointer moved onto a brother's tile marks that tile, and the frame there is the frame
//! without it plus `#333333`; with the window out of focus, or the pointer over the
//! page's UI, there is no hex. The battle's weather is cleared first: its clouds and
//! rain draw over the hex.
//!
//! Skips without a Steam install or a GPU.
//!
//! Run: `cargo test -p bb-app --features ui --test battle_hover_hex`
//!
//! A plain `main` (`harness = false`): the browser host re-runs this binary for its
//! child processes, and starts only once per process.

use std::path::Path;
use std::process::ExitCode;
use std::time::{Duration, Instant};

use bb_app::game::Game;
use bb_assets::Image;
use bb_engine::harness::STEAM_DATA_DIR;
use bb_engine::tactical_player as player;
use bb_render::{Gpu, RenderTarget};
use squirrel_bb::VideoMode;

const NAME: &str = "the_hover_hex_follows_the_pointer_over_a_battle";

/// A battle against bandits, a brother on the first turn (as the `battle_hover` example).
const BATTLE: &str = r#"
	::World.State.m.IsAutosaving = false;
	local screen = ::World.State.getEventScreen();
	if (screen != null && screen.isVisible()) screen.onButtonPressed(0);
	foreach (bro in ::World.getPlayerRoster().getAll()) bro.getBaseProperties().Initiative = 1000;
	local st = ::World.State;
	local p = st.getLocalCombatProperties(st.getPlayer().getPos());
	p.CombatID = "Event";
	p.IsAutoAssigningBases = false;
	p.Entities = [];
	::Const.World.Common.addUnitsToCombat(p.Entities, ::Const.World.Spawn.BanditDefenders, 100, ::Const.Faction.Enemy);
	st.startScriptedCombat(p, false, false, true);
"#;

const IN_WORLD: &str = "\"State\" in ::World && ::World.State != null && ::World.State.getPlayer() != null \
	&& !::World.State.isInLoadingScreen() && !::LoadingScreen.isVisible()";
const INTRO_SHOWN: &str =
	"(function() { local s = ::World.State.getEventScreen(); return s != null && s.isVisible() && !s.isAnimating(); })()";
const IN_BATTLE: &str = "(\"State\" in ::Tactical) && ::Tactical.State != null && !::LoadingScreen.isVisible()";
const BROTHERS_TURN: &str = "(function() { local a = ::Tactical.TurnSequenceBar.getActiveEntity(); \
	return a != null && a.isPlayerControlled(); })()";

fn holds(game: &Game, cond: &str) -> bool {
	player::eval_i64(game.front().engine(), &format!("({cond}) ? 1 : 0")).ok().flatten() == Some(1)
}

/// Frames at 60 a second until `cond` holds (at most `limit`).
fn until(game: &mut Game, cond: &str, limit: Duration, what: &str) -> Result<(), String> {
	let since = Instant::now();
	while !holds(game, cond) {
		game.step(1000.0 / 60.0)?;
		if since.elapsed() > limit {
			return Err(format!("{what}: not after {limit:?}"));
		}
		std::thread::sleep(Duration::from_millis(16));
	}
	Ok(())
}

/// A frame stepped and drawn, read back.
fn frame(game: &mut Game, gpu: &Gpu, target: &RenderTarget) -> Result<Image, String> {
	game.step(1000.0 / 60.0)?;
	game.draw(gpu, target);
	target.read(gpu)
}

/// Per colour channel, the median over the `radius` box at `(x, y)` of how much `after`
/// is brighter than `before`.
fn added(before: &Image, after: &Image, (x, y): (i64, i64), radius: i64) -> [i32; 3] {
	std::array::from_fn(|c| {
		let mut diffs = Vec::new();
		for py in y - radius..=y + radius {
			for px in x - radius..=x + radius {
				let i = ((py * i64::from(before.width) + px) * 4) as usize + c;
				diffs.push(i32::from(after.rgba[i]) - i32::from(before.rgba[i]));
			}
		}
		diffs.sort_unstable();
		diffs[diffs.len() / 2]
	})
}

/// The tile the scene marks as hovered, as square coords.
fn hovered(game: &Game) -> Option<(i64, i64)> {
	let scene = game.front().engine().tactical_scene();
	scene.hover.map(|i| (scene.tiles[i].col, scene.tiles[i].row))
}

fn check(gpu: &Gpu) -> Result<(), String> {
	let mode = VideoMode::DEFAULT;
	let mut game = Game::boot(gpu, Path::new(STEAM_DATA_DIR), "e2e", false, None, mode, None)?;
	let (w, h) = game.screen();
	let target = RenderTarget::new(gpu, w, h);
	until(&mut game, IN_WORLD, Duration::from_secs(300), "the world")?;
	until(&mut game, INTRO_SHOWN, Duration::from_secs(60), "the intro event")?;
	game.run_script(BATTLE)?;
	until(&mut game, IN_BATTLE, Duration::from_secs(120), "the battle")?;
	until(&mut game, BROTHERS_TURN, Duration::from_secs(60), "a brother's turn")?;
	// The camera on the brother, settled: the battle's start, its pictures loaded. No
	// weather: the battle's random clouds and rain draw over the hex, as in the original,
	// and dim what it adds where they drift over the tile.
	game.run_script(
		"::Tactical.getWeather().clear(); \
		::Tactical.getCamera().setPos(::Tactical.TurnSequenceBar.getActiveEntity().getTile().Pos);",
	)?;
	for _ in 0..180 {
		game.step(1000.0 / 60.0)?;
		game.draw(gpu, &target);
		std::thread::sleep(Duration::from_millis(16));
	}
	let tile = player::eval_string(
		game.front().engine(),
		"(function() { local t = ::Tactical.TurnSequenceBar.getActiveEntity().getTile(); return t.SquareCoords.X + \" \" + t.SquareCoords.Y; })()",
	)?
	.ok_or("no brother's tile")?;
	let tile: Vec<i64> = tile.split(' ').map(|v| v.parse().unwrap()).collect();
	let tile = (tile[0], tile[1]);
	// The tile's centre on the screen (`Tactical.getCamera()`'s, y up).
	let scene = game.front().engine().tactical_scene();
	if !scene.clouds.is_empty() || !scene.rain.is_empty() {
		return Err(format!("weather after its clear: {} clouds, {} drops", scene.clouds.len(), scene.rain.len()));
	}
	let t = scene.tiles.iter().find(|t| (t.col, t.row) == tile).ok_or("the brother's tile")?;
	let raised = 40.0 * t.level.min(scene.camera.level.clamp(0, 3)) as f64;
	let (cam, zoom) = (scene.camera.pos, scene.camera.zoom);
	let centre = (
		(f64::from(w) / 2.0 + (t.pos.0 - cam.0) / zoom) as i64,
		(f64::from(h) / 2.0 - (t.pos.1 + raised - cam.1) / zoom) as i64,
	);

	// The pointer onto the tile's centre: the tile is marked, and drawn brighter by the
	// hex's #333333 than with the window out of focus, which marks nothing.
	game.mouse_moved(centre.0, centre.1)?;
	game.keyboard_focus(false);
	let without = frame(&mut game, gpu, &target)?;
	if hovered(&game).is_some() {
		return Err("a hex with the window out of focus".into());
	}
	game.keyboard_focus(true);
	let with = frame(&mut game, gpu, &target)?;
	if hovered(&game) != Some(tile) {
		return Err(format!("hovering {:?}, not the brother's tile {tile:?}", hovered(&game)));
	}
	// #333333 in the battle's light, which the `simple` program multiplies in, alpha
	// and all, before the blend takes the alpha again.
	let [a, r, g, b] = scene.light.color.to_be_bytes();
	let lit = |c: u8| (51.0 * f64::from(c) / 255.0 * f64::from(a) / 255.0).round() as i32;
	let expected = [lit(r), lit(g), lit(b)];
	let on = added(&without, &with, (centre.0, centre.1 + 25), 6);
	let beside = added(&without, &with, (centre.0 + 200, centre.1), 6);
	let near = on.iter().zip(expected).all(|(o, e)| (o - e).abs() <= 1);
	if !near || beside != [0; 3] {
		return Err(format!(
			"the hex adds {on:?} on the tile (not {expected:?}, the light {:08x}) and {beside:?} beside it",
			scene.light.color
		));
	}

	// The pointer over a button of the page (one the page hits there): no hex.
	let button = game.front().session().eval(
		"(function () {
			var all = document.querySelectorAll('.ui-control');
			for (var i = 0; i < all.length; i++) {
				var r = all[i].getBoundingClientRect(), x = r.left + r.width / 2, y = r.top + r.height / 2;
				var hit = document.elementFromPoint(x, y);
				if (all[i].offsetParent !== null && r.width > 10 && r.width < 300 && r.height > 10 && r.height < 300
					&& hit !== null && all[i].contains(hit)) return [x, y];
			}
			return null;
		})()",
	)?;
	let at: Vec<i64> = button.as_array().into_iter().flatten().filter_map(|v| v.as_f64()).map(|v| v as i64).collect();
	let [x, y] = at[..] else { return Err(format!("no button on the page: {button:?}")) };
	game.mouse_moved(x, y)?;
	frame(&mut game, gpu, &target)?;
	if let Some(hover) = hovered(&game) {
		return Err(format!("hovering {hover:?} with the pointer over a button at ({x}, {y})"));
	}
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
	if !Path::new(STEAM_DATA_DIR).exists() {
		return bb_engine::harness::skip_case(NAME, format!("{STEAM_DATA_DIR} not present"));
	}
	let gpu = match Gpu::headless_with(bb_app::front::GPU_FEATURES) {
		Ok(gpu) => gpu,
		Err(e) => return bb_engine::harness::skip_case(NAME, format!("no GPU: {e}")),
	};
	match check(&gpu) {
		Ok(()) => {
			println!("test {NAME} ... ok");
			ExitCode::SUCCESS
		}
		Err(e) => {
			println!("test {NAME} ... FAILED\n{e}");
			ExitCode::FAILURE
		}
	}
}
