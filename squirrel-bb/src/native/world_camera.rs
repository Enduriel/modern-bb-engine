//! `World.getCamera()`: the campaign camera (the original's `WorldCameraBridge` over its
//! camera class, disassembled). Its position is the world point at the
//! centre of the screen. The world state puts it on the player each frame while the
//! camera is locked; clicks and the hover go through `screenToWorld` (and
//! `World.screenToTile`), and the night lights fade in only for places on screen
//! (`isInsideScreen`). See [`Screen`] for the pixel rules.
//!
//! It moves as the original's camera does (see `camera_motion`): `moveTo`,
//! `moveToTile` and `moveToPos` glide there, eased, at 4096 units per second
//! (`moveToPos(x, y, speed)` at that speed, not eased); `jumpTo` and `setPos` are
//! there at once; `move(dx, dy)` shifts it. `zoomTo` and `zoomBy` ease the zoom
//! between 1 / `SceneScale` and 12. The map's bounds (`World.resizeScene`) keep the
//! view on the map. `getPos` rounds to whole units (half away from zero), as the
//! original's does.

use std::cell::RefCell;
use std::rc::Rc;

use squirrel::{ClassBuilder, Native, SQVM, SqClass, SqStrongRef, SqTable, This};

use super::camera_callbacks::{self, MovementCallbacks};
use super::camera_overlays::EntityOverlays;
use super::entity_arg::WorldEntity;
use super::overload::{overload_key, with_dispatcher};
use super::vec::Position;
use super::world_grid::TileHandle as WorldTile;

use super::camera_motion::{Camera, GLIDE_SPEED};
use super::screen::Screen;

/// What the camera shows.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CameraView {
	/// The world point at the centre of the screen.
	pub pos: (f32, f32),
	/// World units per screen pixel.
	pub zoom: f32,
}

impl Default for CameraView {
	fn default() -> Self {
		CameraView {
			pos: (0.0, 0.0),
			zoom: 1.0,
		}
	}
}

/// The camera, shared between its script handle and the engine.
pub(crate) type WorldCamera = Rc<RefCell<Camera>>;

/// What `camera` shows now.
pub(crate) fn view(camera: &WorldCamera) -> CameraView {
	let c = camera.borrow();
	CameraView { pos: c.pos, zoom: c.zoom }
}

/// The furthest the world camera zooms out (`0x4eeaa1`).
const ZOOM_LIMIT: f32 = 12.0;

/// How near `isCenteredOnPos` takes as centred (`0x63d320`).
const CENTRED_ON_POS: f32 = 3.0;

/// Where the world camera starts (`0x4ee9c8`).
const START: (f32, f32) = (2800.0, 2000.0);

/// The camera, its `Level` (the camera class's, shared with the battle's: the world map
/// has no levels, so nothing reads it; 0 at first, probed), and its entity
/// overlays.
struct CameraHandle(WorldCamera, i64, EntityOverlays);

/// The world camera's movement callbacks (see `camera_callbacks`). They hold script
/// functions: the engine clears them before the VM closes.
pub(crate) type WorldCameraCallbacks = Rc<RefCell<MovementCallbacks>>;

/// `createVec(x, y)`.
fn vec(vm: &SQVM, (x, y): (f32, f32)) -> Result<SqStrongRef, String> {
	let create_vec = SqTable::root(vm).get::<SqStrongRef>("createVec").ok_or("createVec missing")?;
	create_vec.call_ret::<SqStrongRef, _>(vm, (f64::from(x), f64::from(y)))?.ok_or_else(|| "createVec returned null".into())
}

/// Where a world entity is (its `getPos()`), or `None` when it has none (a
/// `WeakTableRef` whose entity is gone): such a call does nothing, as the original's.
fn entity_pos(vm: &SQVM, entity: &WorldEntity) -> Option<(f32, f32)> {
	let pos = entity.value.call_method_ret::<SqStrongRef, _>(vm, "getPos", ()).ok().flatten()?;
	pos.with_native(vm, |v: &mut super::vec::Vec2f| (v.x as f32, v.y as f32))
}

/// A world tile's centre.
fn tile_pos(tile: &Native<WorldTile>, native: &str) -> Result<(f32, f32), String> {
	let (x, y) = tile.0.world_pos(native)?;
	Ok((x as f32, y as f32))
}

/// The world point under a pixel.
fn screen_to_world(c: &CameraHandle, vm: &SQVM, (x, y): (i32, i32)) -> Result<SqStrongRef, String> {
	let view = view(&c.0);
	vec(vm, Screen::of(vm).to_world(view.pos, view.zoom, x, y))
}

/// Whether `pos` is on screen, `margin` pixels in.
fn inside_screen(c: &CameraHandle, vm: &SQVM, pos: (f32, f32), margin: i32) -> bool {
	let view = view(&c.0);
	let screen = Screen::of(vm);
	screen.contains(screen.to_screen(view.pos, view.zoom, pos), margin)
}

/// The original rounds a float half away from zero to a whole number.
fn round_half_away(v: f32) -> f32 {
	(if v < 0.0 { v - 0.5 } else { v + 0.5 }) as i32 as f32
}

fn build_class(vm: &mut SQVM, camera: &WorldCamera, callbacks: &WorldCameraCallbacks) -> SqClass<CameraHandle> {
	let mut b = ClassBuilder::<CameraHandle>::new("WorldCamera")
		// The world's camera has no levels: its range is 0 to 0 (disassembled, 0x4eeb31),
		// so setting `Level` or climbing (`climbBy`, the battle camera's 0x4be4c0) keeps 0.
		.property("Level", |c: &CameraHandle| c.1, |c: &mut CameraHandle, v: i64| c.1 = v.clamp(0, 0))
		.method("climbBy", |c: &mut CameraHandle, n: i64| c.1 = c.1.saturating_add(n).clamp(0, 0))
		// Never mirrored on the world map; read only, as the class's.
		.property_ro("IsFlipped", |_c: &CameraHandle| false)
		.property(
			"Zoom",
			|c: &CameraHandle| f64::from(c.0.borrow().zoom),
			|c: &mut CameraHandle, v: f64| c.0.borrow_mut().set_zoom(v as f32),
		)
		.method("getPos", |c: &mut CameraHandle, vm: &SQVM| {
			let (x, y) = c.0.borrow().pos;
			vec(vm, (round_half_away(x), round_half_away(y)))
		})
		.method("moveTo", |c: &mut CameraHandle, vm: &SQVM, entity: WorldEntity| {
			if let Some(p) = entity_pos(vm, &entity) {
				c.0.borrow_mut().glide(p, GLIDE_SPEED, true, 0.0);
			}
		})
		.method("moveToTile", |c: &mut CameraHandle, tile: Native<WorldTile>| -> Result<(), String> {
			let p = tile_pos(&tile, "WorldCamera.moveToTile")?;
			c.0.borrow_mut().glide(p, GLIDE_SPEED, true, 0.0);
			Ok(())
		})
		.method("jumpTo", |c: &mut CameraHandle, vm: &SQVM, entity: WorldEntity| {
			if let Some(p) = entity_pos(vm, &entity) {
				c.0.borrow_mut().set_pos(p);
			}
		})
		.method("isMovingToTile", |c: &mut CameraHandle, tile: Native<WorldTile>| -> Result<bool, String> {
			Ok(c.0.borrow().target() == tile_pos(&tile, "WorldCamera.isMovingToTile")?)
		})
		.method("zoomTo", |c: &mut CameraHandle, zoom: f64, speed: f64| {
			c.0.borrow_mut().zoom_to(zoom as f32, speed as f32)
		})
		.method("zoomBy", |c: &mut CameraHandle, delta: f64| c.0.borrow_mut().zoom_by(delta as f32))
		.method("cancelMovement", |c: &mut CameraHandle| c.0.borrow_mut().cancel())
		.method("worldToScreen", |c: &mut CameraHandle, vm: &SQVM, pos: Position| {
			let view = view(&c.0);
			let (x, y) = Screen::of(vm).to_screen(view.pos, view.zoom, pos.f32());
			vec(vm, (x as f32, y as f32))
		})
		// Within 3 units of `pos` on both axes (`0x4a3ce0`, the camera class's).
		.method("isCenteredOnPos", |c: &mut CameraHandle, pos: Position| c.0.borrow().is_centered_on(pos.f32(), CENTRED_ON_POS));
	// Sqrat overloads, as the original's: the arities it binds. (vec) or (x, y): there at
	// once; (vec) and (x, y) glide eased at the usual speed, (x, y, speed) at that speed;
	// (dx, dy) ends a glide where it is, (vec) shifts its target too; (vec) or (x, y): the
	// world point under a pixel; (pos) or (pos, margin): whether it's on screen.
	b = b
		.method(&overload_key("setPos", 1), |c: &mut CameraHandle, pos: Position| c.0.borrow_mut().set_pos(pos.f32()))
		.method(&overload_key("setPos", 2), |c: &mut CameraHandle, x: f64, y: f64| c.0.borrow_mut().set_pos((x as f32, y as f32)))
		.method(&overload_key("moveToPos", 1), |c: &mut CameraHandle, pos: Position| {
			c.0.borrow_mut().glide(pos.f32(), GLIDE_SPEED, true, 0.0)
		})
		.method(&overload_key("moveToPos", 2), |c: &mut CameraHandle, x: f64, y: f64| {
			c.0.borrow_mut().glide((x as f32, y as f32), GLIDE_SPEED, true, 0.0)
		})
		.method(&overload_key("moveToPos", 3), |c: &mut CameraHandle, x: f64, y: f64, speed: f64| {
			c.0.borrow_mut().glide((x as f32, y as f32), speed as f32, false, 0.0)
		})
		.method(&overload_key("move", 1), |c: &mut CameraHandle, d: Position| c.0.borrow_mut().shift_with_target(d.f32()))
		.method(&overload_key("move", 2), |c: &mut CameraHandle, dx: f64, dy: f64| c.0.borrow_mut().shift((dx as f32, dy as f32)))
		.method(&overload_key("screenToWorld", 1), |c: &mut CameraHandle, vm: &SQVM, Position(x, y): Position| {
			screen_to_world(c, vm, (x as i32, y as i32))
		})
		.method(&overload_key("screenToWorld", 2), |c: &mut CameraHandle, vm: &SQVM, x: f64, y: f64| {
			screen_to_world(c, vm, (x as i32, y as i32))
		})
		.method(&overload_key("isInsideScreen", 1), |c: &mut CameraHandle, vm: &SQVM, pos: Position| inside_screen(c, vm, pos.f32(), 0))
		.method(&overload_key("isInsideScreen", 2), |c: &mut CameraHandle, vm: &SQVM, pos: Position, margin: i64| {
			inside_screen(c, vm, pos.f32(), margin as i32)
		});
	for name in ["setPos", "moveToPos", "move", "screenToWorld", "isInsideScreen"] {
		b = with_dispatcher(b, name);
	}
	// `update` fires the camera's moved-callbacks (none registered here); the world
	// camera has no levels to climb.
	// The camera class's entity overlays (see `camera_overlays`); vanilla uses them only
	// in battles.
	b = b
		.method("addEntityOverlay", |c: &mut CameraHandle, vm: &SQVM, overlay: SqTable| c.2.add(vm, &overlay, |_| Some((0, 0))))
		.method("removeEntityOverlay", |c: &mut CameraHandle, vm: &SQVM, entity: WorldEntity| c.2.remove(vm, &entity.value))
		.method("removeEntityOverlays", |c: &mut CameraHandle| c.2.clear())
		.method("queryEntityOverlays", |c: &mut CameraHandle, vm: &SQVM| c.2.states(vm));
	// Its movement callbacks (see `camera_callbacks`). They run scripts, so they reach the
	// lists through `callbacks` rather than the instance's payload.
	let (register, unregister, update) = (callbacks.clone(), callbacks.clone(), callbacks.clone());
	let moving = camera.clone();
	b = b
		.native_method("registerCallbacks", move |vm: &SQVM, this: This, start: SqStrongRef, end: SqStrongRef| {
			register.borrow_mut().register(this.to_strong(vm), start, end)
		})
		.native_method("unregisterCallbacks", move |start: SqStrongRef, end: SqStrongRef| unregister.borrow_mut().unregister(&start, &end))
		.native_method("update", move |vm: &SQVM| {
			let due = update.borrow_mut().due(moving.borrow().is_moving());
			camera_callbacks::fire(vm, due);
		});
	// The overlays' screen positions are visual.
	for name in ["render", "updateEntityOverlays"] {
		let stub = super::stubs::name(format!("World.getCamera().{name}"));
		b = b.method(name, move |_c: &mut CameraHandle| super::stubs::note(stub));
	}
	b.build(vm)
}

/// The camera instance for `World.getCamera()`, the camera it drives, and its movement
/// callbacks.
pub(crate) fn instance(vm: &mut SQVM) -> (SqStrongRef, WorldCamera, WorldCameraCallbacks) {
	let callbacks = WorldCameraCallbacks::default();
	let mut start = Camera::new((1920, 1080), ZOOM_LIMIT);
	start.shift(START);
	let camera = Rc::new(RefCell::new(start));
	let class = build_class(vm, &camera, &callbacks);
	(class.instantiate(vm, CameraHandle(camera.clone(), 0, EntityOverlays::default())), camera, callbacks)
}

/// `World.screenToTile(x, y)`: the tile under a pixel, as `World.worldToTile` of the
/// world point there (`0x4ce080`).
pub(crate) fn screen_to_tile(vm: &SQVM, camera: &WorldCamera, x: i32, y: i32) -> Result<Option<SqStrongRef>, String> {
	let view = view(camera);
	let at = vec(vm, Screen::of(vm).to_world(view.pos, view.zoom, x, y))?;
	let world = SqTable::root(vm).get::<SqStrongRef>("World").ok_or("World missing")?;
	world.call_method_ret::<SqStrongRef, _>(vm, "worldToTile", (at,))
}

#[cfg(test)]
mod tests {
	use super::round_half_away;

	#[test]
	fn get_pos_rounds_half_away_from_zero() {
		assert_eq!(round_half_away(1.5), 2.0);
		assert_eq!(round_half_away(1.49), 1.0);
		assert_eq!(round_half_away(-1.5), -2.0);
		assert_eq!(round_half_away(-0.4), 0.0);
	}
}
