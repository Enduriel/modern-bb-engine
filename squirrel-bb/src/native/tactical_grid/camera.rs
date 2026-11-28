//! `Tactical.getCamera()`: the battle camera. The host chooses how it moves
//! ([`BattleCamera`]):
//! - Instant (headless, the default): moves arrive at once, so the AI's waits on it
//!   (`agent.IsCameraReady`) always pass: it is never moving, always centred, and
//!   everything is on screen.
//! - Glides (the windowed game): as the original's (its bindings, `0x4bebb0`…, over
//!   the camera class of `camera_motion`): `moveToTile` and `moveTo` glide eased at
//!   4096 units per second, `moveToTileSlowly` at 512, `setPos` and `jumpTo` are there
//!   at once; zooms ease between 1 / `SceneScale` and 4; the map's bounds (from two
//!   tiles beyond it) keep the view on it; `isCenteredOnTile` allows 3 units,
//!   `isCenteredOn` 64. The AI then waits for the camera, as in the original.
//!
//! Its position (what's at the centre of the screen) is real either way, for
//! `screenToWorld` and `Tactical.screenToTile`, which turn clicks into tiles.
//!
//! Its `Level` (how many height levels are drawn raised) is logic, not just looks:
//! picking (`Tactical.worldToTile`) treats tiles above it as lower. Scripts set it
//! from `getBestLevelForTile` as the action moves, and the battle starts with
//! `setLevelToHighestOnMap`; both are the original's, disassembled.

use squirrel::{ClassBuilder, Native, SQVM, SqClass, SqStrongRef, SqTable};

use super::{Grid, TacticalGridState, TileHandle};
use crate::native::camera_callbacks::MovementCallbacks;
use crate::native::camera_overlays::EntityOverlays;
use super::orientation::View;
use crate::native::entity_arg::TacticalEntity;
use crate::native::overload::{overload_key, with_dispatcher};
use crate::native::vec::Position;
use crate::native::camera_motion::{Camera, GLIDE_SPEED};
use crate::native::screen::Screen;

/// How the battle camera moves (see the module docs).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum BattleCamera {
	/// At once: a battle paces the same at any frame rate (draw-exact battles and the
	/// combat goldens depend on it).
	#[default]
	Instant,
	/// As the original's, over real time; the AI waits for its moves.
	Glides,
}

/// The furthest the battle camera zooms out (`0x4ceb1d`).
const ZOOM_LIMIT: f32 = 4.0;

/// `moveToTileSlowly`'s speed (`0x4bec95`).
const SLOW_SPEED: f32 = 512.0;

/// How close `isCenteredOnPos` takes as centred (`0x63d320`).
const CENTRED_ON_POS: f32 = 3.0;

/// How close counts as centred: on a tile, on an entity (`0x4beaaa`, `0x4beb4e`).
const CENTRED_ON_TILE: f32 = 3.0;
const CENTRED_ON_ENTITY: f32 = 64.0;

/// The camera's script-visible fields.
pub(crate) struct CameraState {
	pub level: i64,
	pub zoom: f64,
	pub flipped: bool,
	/// The world position at the centre of the screen.
	pub pos: (f64, f64),
	/// The entities with an orientation overlay (the round portrait shown for a unit
	/// the map doesn't show, see `orientation`), in the order they were added.
	pub overlays: EntityOverlays,
	/// The gliding camera, with [`BattleCamera::Glides`]: it holds the position and
	/// zoom then.
	pub glide: Option<Camera>,
	/// `registerCallbacks`' functions (see `camera_callbacks`).
	pub callbacks: MovementCallbacks,
}

impl CameraState {
	/// What's at the centre of the screen.
	pub fn pos(&self) -> (f64, f64) {
		match &self.glide {
			Some(c) => (f64::from(c.pos.0), f64::from(c.pos.1)),
			None => self.pos,
		}
	}

	/// World units per screen pixel.
	pub fn zoom(&self) -> f64 {
		self.glide.as_ref().map_or(self.zoom, |c| f64::from(c.zoom))
	}

	/// Move this way from now on.
	pub fn set_mode(&mut self, mode: BattleCamera) {
		self.glide = (mode == BattleCamera::Glides).then(|| Camera::new((1920, 1080), ZOOM_LIMIT));
	}

	/// Keep a gliding camera's view on a `width` × `height` map: between the tiles at
	/// axial `(-2, -2)` and `(width + 1, height - width / 2 + 1)` (`0x4cf65d`).
	pub fn bound_to_map(&mut self, width: i64, height: i64) {
		let Some(c) = self.glide.as_mut() else { return };
		let [x0, y0, x1, y1] = map_bounds(width, height);
		c.set_bounds((x0, y0), (x1, y1));
	}

	/// What the overlays' placing reads of the camera on a `screen`-sized screen, over
	/// a `width` × `height` map (see `orientation`). An instant camera shows
	/// everything, so it puts no overlay on an edge.
	pub(super) fn overlay_view(&self, screen: (i32, i32), (width, height): (i64, i64), offscreen_overlays: bool) -> View {
		let pos = self.pos();
		let zoom = self.zoom() as f32;
		let (extent, bounds) = match &self.glide {
			Some(c) => (c.extent(), c.bounds()),
			None => {
				let round = |v: f32| (if v < 0.0 { v - 0.5 } else { v + 0.5 }) as i32 as f32;
				((round(screen.0 as f32 * zoom), round(screen.1 as f32 * zoom)), None)
			}
		};
		View {
			pos: (pos.0 as f32, pos.1 as f32),
			zoom,
			screen,
			extent,
			bounds: bounds.unwrap_or_else(|| map_bounds(width, height)),
			level: self.level,
			offscreen_overlays: offscreen_overlays && self.glide.is_some(),
		}
	}
}

/// What a camera may show of a `width` × `height` map: between the tiles at axial
/// `(-2, -2)` and `(width + 1, height - width / 2 + 1)` (`0x4cf65d`), as
/// `[min x, min y, max x, max y]`.
fn map_bounds(width: i64, height: i64) -> [f32; 4] {
	let pos = |q: i64, r: i64| {
		let (x, y) = super::tile_pos(q, r + q / 2);
		(x as f32, y as f32)
	};
	let ((x0, y0), (x1, y1)) = (pos(-2, -2), pos(width + 1, height - width / 2 + 1));
	[x0, y0, x1, y1]
}

impl Default for CameraState {
	fn default() -> Self {
		CameraState {
			level: 0,
			zoom: 1.0,
			flipped: false,
			pos: (0.0, 0.0),
			overlays: EntityOverlays::default(),
			glide: None,
			callbacks: Default::default(),
		}
	}
}


/// `screenToWorld(x, y)`: the world point under screen pixel `(x, y)`, the camera's
/// position being the centre of the screen: the original's rule (see [`Screen`]),
/// probed at 2560x1440. (The original clamps `Zoom`: 2.0 reads back as 1.640625. Ours
/// doesn't; nothing logic-side zooms.)
pub(super) fn screen_to_world(camera: &CameraState, vm: &SQVM, x: f64, y: f64) -> (f64, f64) {
	let (px, py) = camera.pos();
	let (wx, wy) = Screen::of(vm).to_world((px as f32, py as f32), camera.zoom() as f32, x as i32, y as i32);
	(f64::from(wx), f64::from(wy))
}

/// Where an entity is (its `getPos()`), or `None` when it has none (a `WeakTableRef`
/// whose entity is gone): such a call does nothing, as the original's.
fn entity_pos(vm: &SQVM, entity: &TacticalEntity) -> Option<(f64, f64)> {
	let pos = entity.value.call_method_ret::<SqStrongRef, _>(vm, "getPos", ()).ok().flatten()?;
	pos.with_native(vm, |v: &mut crate::native::vec::Vec2f| (v.x, v.y))
}

/// The lowest and highest camera levels: the range a battle gives its camera
/// (disassembled, 0x4cebad).
const MIN_LEVEL: i64 = 0;
const MAX_LEVEL: i64 = 3;

/// The camera's level after `Level = level` or `climbBy`: kept in its range, as the
/// original's setter (0x4be200) and `climbBy` (0x4be4c0) keep it.
pub(crate) fn clamp_level(level: i64) -> i64 {
	level.clamp(MIN_LEVEL, MAX_LEVEL)
}

pub(crate) struct CameraHandle(Grid);

/// `setLevelToHighestOnMap()`: the highest tile level on the map (the original scans
/// column by column and stops at 3), within the camera's range.
fn highest_level(g: &TacticalGridState) -> i64 {
	let mut highest = 0;
	'scan: for col in 0..g.width {
		for row in 0..g.height {
			let level = g.tiles[g.idx(col, row).expect("on the map")].level;
			if level > highest {
				highest = level;
				if highest == 3 {
					break 'scan;
				}
			}
		}
	}
	highest.clamp(MIN_LEVEL, MAX_LEVEL)
}

/// `getBestLevelForTile(tile)` with the camera at `current`: at least the tile's level
/// (or the level of what stands on it), at most 3 above. If something stands there
/// and the tile in front of it (the row below) is 2+ levels higher, exactly its level,
/// so the rise in front is drawn flat and doesn't hide it.
fn best_level(g: &TacticalGridState, id: usize, current: i64) -> i64 {
	let t = &g.tiles[id];
	let level = t.level;
	if current < level {
		return level;
	}
	let hidden = t.occupant.is_some()
		&& g.idx_axial(t.q, t.r - 1).is_some_and(|front| g.tiles[front].level - level >= 2);
	if hidden {
		return level;
	}
	current.min(level + 3)
}

impl TacticalGridState {
	/// `entity.isOccludedByTerrain()` for a unit on `tile`: the tile in front of it (the
	/// row below) is 2+ levels higher, so it would be drawn over the unit; never with the
	/// camera flipped (disassembled, 0x4c3030).
	pub(crate) fn occluded_by_terrain(&self, tile: usize) -> bool {
		if self.camera.flipped {
			return false;
		}
		let t = &self.tiles[tile];
		self.idx_axial(t.q, t.r - 1).is_some_and(|front| self.tiles[front].level - t.level >= 2)
	}
}

/// Whether the player lets the camera follow height (`AdjustCameraLevel`); without it
/// `getBestLevelForTile` keeps the current level.
fn adjusts_level(vm: &SQVM) -> bool {
	SqTable::root(vm)
		.get::<SqTable>("Settings")
		.and_then(|s| s.get::<SqStrongRef>("getGameplaySettings"))
		.and_then(|f| f.call_ret::<SqStrongRef, _>(vm, ()).ok().flatten())
		.and_then(|t| t.as_table(vm))
		.and_then(|t| t.get::<bool>("AdjustCameraLevel"))
		.unwrap_or(true)
}

pub(super) fn build_class(vm: &mut SQVM, grid: &Grid) -> SqClass<CameraHandle> {
	let mut b = ClassBuilder::<CameraHandle>::new("TacticalCamera")
		.property("Level", |c: &CameraHandle| c.0.borrow().camera.level, |c: &mut CameraHandle, v: i64| {
			c.0.borrow_mut().camera.level = clamp_level(v);
		})
		.property("Zoom", |c: &CameraHandle| c.0.borrow().camera.zoom(), |c: &mut CameraHandle, v: f64| {
			let camera = &mut c.0.borrow_mut().camera;
			match camera.glide.as_mut() {
				Some(g) => g.set_zoom(v as f32),
				None => camera.zoom = v,
			}
		})
		// Read only: the engine flips it (see `TacticalGrid::set_camera_flipped`).
		.property_ro("IsFlipped", |c: &CameraHandle| c.0.borrow().camera.flipped)
		.method("setLevelToHighestOnMap", |c: &mut CameraHandle| {
			let level = highest_level(&c.0.borrow());
			c.0.borrow_mut().camera.level = level;
		})
		.method("getBestLevelForTile", |c: &mut CameraHandle, vm: &SQVM, tile: Native<TileHandle>| -> Result<i64, String> {
			let g = c.0.borrow();
			let id = tile.0.id_in(&g, "TacticalCamera.getBestLevelForTile")?;
			let current = g.camera.level;
			if !adjusts_level(vm) {
				return Ok(current);
			}
			Ok(best_level(&g, id, current))
		})
		// Instant, it's always where it's asked to be; gliding, as the original.
		.method("isCenteredOn", |c: &mut CameraHandle, vm: &SQVM, entity: TacticalEntity| {
			let target = entity_pos(vm, &entity);
			centred(&c.0.borrow().camera, target, CENTRED_ON_ENTITY)
		})
		.method("isCenteredOnTile", |c: &mut CameraHandle, tile: Native<TileHandle>| -> Result<bool, String> {
			let g = c.0.borrow();
			let target = tile_pos(&g, &tile, "TacticalCamera.isCenteredOnTile")?;
			Ok(centred(&g.camera, target, CENTRED_ON_TILE))
		})
		.method("isMoving", |c: &mut CameraHandle| c.0.borrow().camera.glide.as_ref().is_some_and(Camera::is_moving))
		.method("isMovingToTile", |c: &mut CameraHandle, tile: Native<TileHandle>| -> Result<bool, String> {
			let g = c.0.borrow();
			let p = tile_pos(&g, &tile, "TacticalCamera.isMovingToTile")?;
			let Some(glide) = g.camera.glide.as_ref() else { return Ok(false) };
			Ok(p.is_some_and(|p| glide.target() == (p.0 as f32, p.1 as f32)))
		})
		.method("getPos", |c: &mut CameraHandle, vm: &SQVM| super::vec(vm, c.0.borrow().camera.pos()))
		.method("moveToTileSlowly", |c: &mut CameraHandle, tile: Native<TileHandle>| -> Result<(), String> {
			let p = tile_pos(&c.0.borrow(), &tile, "TacticalCamera.moveToTileSlowly")?;
			if let Some(p) = p {
				glide(&mut c.0.borrow_mut().camera, p, SLOW_SPEED, 0.0);
			}
			Ok(())
		})
		// Within 3 units of `pos` on both axes (`0x4a3ce0`, the camera class's).
		.method("isCenteredOnPos", |c: &mut CameraHandle, Position(x, y): Position| {
			centred(&c.0.borrow().camera, Some((x, y)), CENTRED_ON_POS)
		})
		// The pixel a world position is at.
		.method("worldToScreen", |c: &mut CameraHandle, vm: &SQVM, Position(x, y): Position| -> Result<Option<SqStrongRef>, String> {
			let (cx, cy) = c.0.borrow().camera.pos();
			let zoom = c.0.borrow().camera.zoom() as f32;
			let (px, py) = Screen::of(vm).to_screen((cx as f32, cy as f32), zoom, (x as f32, y as f32));
			super::vec(vm, (f64::from(px), f64::from(py)))
		})
		// The orientation overlays (see `camera_overlays` and `orientation`):
		// `addEntityOverlay({ entity, image })`.
		.method("addEntityOverlay", |c: &mut CameraHandle, vm: &SQVM, overlay: SqTable| {
			let sprites = c.0.borrow().sprites.clone();
			let size = |brush: &str| super::orientation::brush_size(&sprites, brush);
			c.0.borrow_mut().camera.overlays.add(vm, &overlay, size)
		})
		.method("removeEntityOverlay", |c: &mut CameraHandle, vm: &SQVM, entity: TacticalEntity| {
			c.0.borrow_mut().camera.overlays.remove(vm, &entity.value)
		})
		.method("removeEntityOverlays", |c: &mut CameraHandle| c.0.borrow_mut().camera.overlays.clear())
		.method("updateEntityOverlays", |c: &mut CameraHandle, vm: &SQVM| {
			super::orientation::update(&c.0, vm, false);
		})
		.method("queryEntityOverlays", |c: &mut CameraHandle, vm: &SQVM| super::orientation::update(&c.0, vm, true))
		.method("render", |c: &mut CameraHandle, vm: &SQVM| super::orientation::render(&c.0, vm));
	// Sqrat overloads, as the original's: the arities it binds. To a position, a tile or
	// an entity: at once, or gliding (eased; a second argument is how close is close
	// enough).
	b = b
		.method(&overload_key("setPos", 1), |c: &mut CameraHandle, Position(x, y): Position| jump(&mut c.0.borrow_mut().camera, (x, y)))
		.method(&overload_key("setPos", 2), |c: &mut CameraHandle, x: f64, y: f64| jump(&mut c.0.borrow_mut().camera, (x, y)))
		.method(&overload_key("jumpTo", 1), |c: &mut CameraHandle, vm: &SQVM, entity: TacticalEntity| {
			if let Some(p) = entity_pos(vm, &entity) {
				jump(&mut c.0.borrow_mut().camera, p);
			}
		})
		.method(&overload_key("moveTo", 1), |c: &mut CameraHandle, vm: &SQVM, entity: TacticalEntity| glide_to_entity(c, vm, &entity, 0.0))
		.method(&overload_key("moveTo", 2), |c: &mut CameraHandle, vm: &SQVM, entity: TacticalEntity, radius: f64| {
			glide_to_entity(c, vm, &entity, radius as f32)
		})
		.method(&overload_key("moveToTile", 1), |c: &mut CameraHandle, tile: Native<TileHandle>| glide_to_tile(c, &tile, 0.0))
		.method(&overload_key("moveToTile", 2), |c: &mut CameraHandle, tile: Native<TileHandle>, radius: f64| {
			glide_to_tile(c, &tile, radius as f32)
		})
		// (vec) and (x, y) glide eased at the usual speed; (x, y, speed) at that speed, as
		// the world camera's (the camera class's).
		.method(&overload_key("moveToPos", 1), |c: &mut CameraHandle, Position(x, y): Position| move_to_pos(c, (x, y), None))
		.method(&overload_key("moveToPos", 2), |c: &mut CameraHandle, x: f64, y: f64| move_to_pos(c, (x, y), None))
		.method(&overload_key("moveToPos", 3), |c: &mut CameraHandle, x: f64, y: f64, speed: f64| {
			move_to_pos(c, (x, y), Some(speed as f32))
		})
		// (pos) or (pos, margin); an instant camera shows everything.
		.method(&overload_key("isInsideScreen", 1), |c: &mut CameraHandle, vm: &SQVM, Position(x, y): Position| {
			inside_screen(c, vm, (x, y), 0)
		})
		.method(&overload_key("isInsideScreen", 2), |c: &mut CameraHandle, vm: &SQVM, Position(x, y): Position, margin: i64| {
			inside_screen(c, vm, (x, y), margin as i32)
		})
		// (vec) or (x, y): the world point under a pixel.
		.method(&overload_key("screenToWorld", 1), |c: &mut CameraHandle, vm: &SQVM, Position(x, y): Position| {
			super::vec(vm, screen_to_world(&c.0.borrow().camera, vm, x, y))
		})
		.method(&overload_key("screenToWorld", 2), |c: &mut CameraHandle, vm: &SQVM, x: f64, y: f64| {
			super::vec(vm, screen_to_world(&c.0.borrow().camera, vm, x, y))
		});
	for name in ["setPos", "jumpTo", "moveTo", "moveToTile", "moveToPos", "isInsideScreen", "screenToWorld"] {
		b = with_dispatcher(b, name);
	}
	b = b.method("moveToExactly", |c: &mut CameraHandle, vm: &SQVM, entity: TacticalEntity| glide_to_entity(c, vm, &entity, 0.0));
	// Zooming and panning ease or shift only a gliding camera; instant, they're looks.
	b = b
		.method("zoomTo", |c: &mut CameraHandle, zoom: f64, speed: f64| {
			if let Some(g) = c.0.borrow_mut().camera.glide.as_mut() {
				g.zoom_to(zoom as f32, speed as f32);
			}
		})
		.method("zoomBy", |c: &mut CameraHandle, delta: f64| {
			if let Some(g) = c.0.borrow_mut().camera.glide.as_mut() {
				g.zoom_by(delta as f32);
			}
		})
		.method("cancelMovement", |c: &mut CameraHandle| {
			if let Some(g) = c.0.borrow_mut().camera.glide.as_mut() {
				g.cancel();
			}
		});
	// (dx, dy) ends a glide where it is; (vec) shifts its target too.
	b = b
		.method(&overload_key("move", 1), |c: &mut CameraHandle, Position(x, y): Position| {
			if let Some(glide) = c.0.borrow_mut().camera.glide.as_mut() {
				glide.shift_with_target((x as f32, y as f32));
			}
		})
		.method(&overload_key("move", 2), |c: &mut CameraHandle, dx: f64, dy: f64| {
			if let Some(glide) = c.0.borrow_mut().camera.glide.as_mut() {
				glide.shift((dx as f32, dy as f32));
			}
		})
		// quake(from, to, strength, out, back) along the way from one entity to the other,
		// or quake(direction, strength, out, back): a gliding camera shakes.
		.method(
			&overload_key("quake", 4),
			|c: &mut CameraHandle, vm: &SQVM, Position(x, y): Position, strength: f64, out: f64, back: f64| {
				quake(c, vm, (x as f32, y as f32), (strength, out, back));
			},
		)
		.method(
			&overload_key("quake", 5),
			|c: &mut CameraHandle, vm: &SQVM, from: TacticalEntity, to: TacticalEntity, strength: f64, out: f64, back: f64| {
				// The entities' positions first: their `getPos` reads the grid.
				let (Some(from), Some(to)) = (entity_pos(vm, &from), entity_pos(vm, &to)) else { return };
				let (dx, dy) = ((to.0 - from.0) as f32, (to.1 - from.1) as f32);
				if dx == 0.0 && dy == 0.0 {
					return;
				}
				let inv = 1.0 / f64::from(dy * dy + dx * dx).sqrt() as f32;
				quake(c, vm, (inv * dx, inv * dy), (strength, out, back));
			},
		);
	b = with_dispatcher(b, "move");
	b = with_dispatcher(b, "quake");
	// climbBy(n): the level n higher (lower, negative), kept in range; the battle
	// topbar's map level buttons climb 1 and -1. Picking, the tiles drawn raised and the
	// orientation overlays all follow the level.
	b = b.method("climbBy", |c: &mut CameraHandle, n: i64| {
		let mut g = c.0.borrow_mut();
		g.camera.level = clamp_level(g.camera.level.saturating_add(n));
	});
	b = super::camera_callbacks::add(b, grid);
	b.build(vm)
}

/// `tile.Pos` for a tile argument, or the error `native` raises for a tile of a map that
/// no longer exists.
fn tile_pos(g: &TacticalGridState, tile: &Native<TileHandle>, native: &str) -> Result<Option<(f64, f64)>, String> {
	let id = tile.0.id_in(g, native)?;
	Ok(g.tiles.get(id).map(|t| t.world_pos()))
}

/// Glide to an entity's position (`radius`: how close to stop, 0 to land on it).
fn glide_to_entity(c: &CameraHandle, vm: &SQVM, entity: &TacticalEntity, radius: f32) {
	// The entity's position first: its `getPos` reads the grid.
	if let Some(p) = entity_pos(vm, entity) {
		glide(&mut c.0.borrow_mut().camera, p, GLIDE_SPEED, radius);
	}
}

/// Glide to a tile's centre.
fn glide_to_tile(c: &CameraHandle, tile: &Native<TileHandle>, radius: f32) -> Result<(), String> {
	let p = tile_pos(&c.0.borrow(), tile, "TacticalCamera.moveToTile")?;
	if let Some(p) = p {
		glide(&mut c.0.borrow_mut().camera, p, GLIDE_SPEED, radius);
	}
	Ok(())
}

/// `moveToPos`: eased at the usual speed, or at `speed` not eased.
fn move_to_pos(c: &CameraHandle, p: (f64, f64), speed: Option<f32>) {
	let camera = &mut c.0.borrow_mut().camera;
	match camera.glide.as_mut() {
		Some(g) => g.glide((p.0 as f32, p.1 as f32), speed.unwrap_or(GLIDE_SPEED), speed.is_none(), 0.0),
		None => camera.pos = p,
	}
}

/// `isInsideScreen`: whether `pos` is on screen, `margin` pixels in; an instant camera
/// shows everything.
fn inside_screen(c: &CameraHandle, vm: &SQVM, pos: (f64, f64), margin: i32) -> bool {
	let g = c.0.borrow();
	if g.camera.glide.is_none() {
		return true;
	}
	let (cx, cy) = g.camera.pos();
	let screen = Screen::of(vm);
	let pixel = screen.to_screen((cx as f32, cy as f32), g.camera.zoom() as f32, (pos.0 as f32, pos.1 as f32));
	screen.contains(pixel, margin)
}

/// A quake along `dir` (strength, time out, time back) on virtual time; only a gliding
/// camera shakes.
fn quake(c: &CameraHandle, vm: &SQVM, dir: (f32, f32), (strength, out, back): (f64, f64, f64)) {
	let now = crate::native::sprite_color::virtual_time(vm);
	if let Some(glide) = c.0.borrow_mut().camera.glide.as_mut() {
		glide.quake(dir, strength as f32, out as f32, back as f32, now);
	}
}

/// Whether the camera is centred on `target` within `tolerance`; instant, always.
fn centred(camera: &CameraState, target: Option<(f64, f64)>, tolerance: f32) -> bool {
	match (&camera.glide, target) {
		(None, _) => true,
		(Some(g), Some(p)) => g.is_centered_on((p.0 as f32, p.1 as f32), tolerance),
		(Some(_), None) => false,
	}
}

/// Put the camera on `p` at once.
fn jump(camera: &mut CameraState, p: (f64, f64)) {
	match camera.glide.as_mut() {
		Some(g) => g.set_pos((p.0 as f32, p.1 as f32)),
		None => camera.pos = p,
	}
}

/// Glide to `p` at `speed`, eased; instant, jump.
fn glide(camera: &mut CameraState, p: (f64, f64), speed: f32, radius: f32) {
	match camera.glide.as_mut() {
		Some(g) => g.glide((p.0 as f32, p.1 as f32), speed, true, radius),
		None => camera.pos = p,
	}
}

/// The one camera instance (for `Tactical.getCamera`).
pub(super) fn instance(vm: &SQVM, class: &SqClass<CameraHandle>, grid: &Grid) -> SqStrongRef {
	class.instantiate(vm, CameraHandle(grid.clone()))
}

#[cfg(test)]
mod tests {
	use super::{TacticalGridState, best_level, highest_level};

	#[test]
	fn levels_follow_the_map() {
		let mut g = TacticalGridState::for_test(8, 8);
		assert_eq!(highest_level(&g), 0);
		let a = g.idx(3, 3).unwrap();
		g.tiles[a].level = 2;
		assert_eq!(highest_level(&g), 2);
		// Empty tile: raised to it, else kept.
		assert_eq!(best_level(&g, a, 0), 2);
		assert_eq!(best_level(&g, a, 3), 3);
		let low = g.idx(3, 4).unwrap();
		assert_eq!(best_level(&g, low, 1), 1);
	}

	#[test]
	fn a_unit_is_occluded_by_terrain_two_levels_higher_in_front() {
		let mut g = TacticalGridState::for_test(8, 8);
		let unit = g.idx(3, 4).unwrap();
		let (q, r) = (g.tiles[unit].q, g.tiles[unit].r);
		let front = g.idx_axial(q, r - 1).unwrap();
		g.tiles[front].level = 1;
		assert!(!g.occluded_by_terrain(unit));
		g.tiles[front].level = 2;
		assert!(g.occluded_by_terrain(unit));
		g.camera.flipped = true;
		assert!(!g.occluded_by_terrain(unit));
	}
}
