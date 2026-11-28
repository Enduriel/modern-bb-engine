//! The World entity host: `World.spawnLocation` + the native methods every world
//! entity (settlement / location / party) needs that aren't defined in script.
//!
//! BB's world entities are real `.nut` classes (`world_entity` ← `location` ←
//! `settlement`, etc.) whose *script* half defines `onInit`/`create`/gameplay, while a
//! C++ base supplies the engine primitives — identity, tile binding, and the
//! sprite/label render handles. We keep the real script classes (for mod + seed
//! fidelity) and inject the engine primitives, using the shared-method registry
//! approach of [`RootState`](crate::RootState).
//!
//! ## Where the natives go
//!
//! Like the original engine, the natives are injected onto the instance's **base**
//! class-level table (bound to the leaf), and every level's identity is registered
//! against the entity's record; see [`super::inject`] and [`crate::class`].
//!
//! Rendering is deliberately stubbed: `addSprite`/`addLabel` return live-but-inert
//! [`SpriteData`]/[`LabelData`] objects (readable/writable props, zero rendering).
//! `getTile`, `getPos`, `setPos` and `move` read the grid and make vectors directly
//! ([`WorldAccess`]), not through `World.getTile` and `createVec`.
//!
//! Host-owned (holds [`SqStrongRef`]s): **[`clear`](WorldEntities::clear) before VM
//! close** ([`Engine`](crate::Engine) does it).

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use squirrel::{ClassBuilder, IdentityMap, Number, SQVM, SqArray, SqBytes, SqClass, SqStrongRef, SqTable};

use super::inject::{Natives, inject_natives};
use super::overload::{make_dispatcher, overload_key, single_overload};
use super::vec::{Position, TileCoords, VecClass};
use super::world_grid::GridAccess;
use super::world_layout;
use super::world_query::{self, QueryEntity};
use crate::module::Instantiator;
use crate::native::{EntityIds, Sprites};
use crate::native::moving_sprites::Moving;
use crate::native::spin::Spin;
use crate::native::sprite_anim::Anim;
use crate::native::sprite_class::{self, Flag, Kind, Num, SpriteHandle, SpriteState};
use crate::native::sprite_color::{SpriteColor, real_time};

mod draw_key;
mod footprints;
mod hover;
mod memory;
mod movement;
mod original;
pub(crate) use original::{argb, rgba};
mod persist;
mod render;
use super::sprite_slots as slots;
mod sprites;
mod think;
mod view;

/// A render sprite handle (`entity.addSprite(name)`): what scripts set on it, which
/// the renderer reads through the world scene.
#[derive(Clone)]
struct SpriteData {
	/// Shared with the brushes' names and the scenes a renderer reads.
	brush: std::rc::Rc<str>,
	/// `Color` (and `Alpha`), with any fade in progress.
	color: SpriteColor,
	scale: f64,
	visible: bool,
	ignore_ambient: bool,
	/// From the entity's position, in world units with y up (`setOffset`,
	/// `setSpriteOffset`).
	offset: (f64, f64),
	/// Mirrored left to right (`setHorizontalFlipping`).
	flipped: bool,
	/// `setSpriteScaling(name, false)` turns it off.
	scaling: bool,
	/// `setSpriteColorization(name, false)` turns it off.
	colorization: bool,
	/// Drawn into the entity's portrait (`setSpriteRenderToTexture`, on by default).
	in_portrait: bool,
	/// Degrees, counter-clockwise (`Rotation`).
	rotation: f32,
	saturation: f64,
	/// `Highlight` (ARGB), blended over the sprite by `HighlightFactor`.
	highlight: u32,
	highlight_factor: f64,
	ignore_camera_flip: bool,
	/// Its `Torque` (see `spin`).
	spin: Spin,
	/// The frame of its brush it shows (see `sprite_anim`).
	anim: Anim,
	/// The flag bits its brush calls left (see [`Sprites::brush_bits`]), which the
	/// original saves.
	brush_bits: u32,
	/// The entity it was made for (see [`Owner`]).
	owner: Option<Owner>,
}

/// An entity whose sprites may change on their own (see `moving_sprites`): its record's
/// index and id (a slot taken by a new entity has a new id).
type Owner = (usize, i64);

impl SpriteData {
	/// Whether a frame may change it on its own, as a sprite of `rec` (see
	/// [`SpriteState::may_move`]): a hidden entity's sprites aren't drawn, so their fades
	/// wait (`setVisible(true)` notes it again).
	fn moves_in(&self, rec: &EntityRecord) -> bool {
		if rec.visible { self.may_move() } else { self.may_turn() }
	}

	/// A new sprite of entity `owner`.
	fn fresh(owner: Option<Owner>) -> Self {
		SpriteData {
			brush: "".into(),
			color: SpriteColor::default(),
			scale: 1.0,
			visible: true,
			ignore_ambient: false,
			offset: (0.0, 0.0),
			flipped: false,
			scaling: true,
			colorization: true,
			in_portrait: true,
			rotation: 0.0,
			saturation: 1.0,
			highlight: 0,
			highlight_factor: 0.0,
			ignore_camera_flip: false,
			spin: Spin::default(),
			anim: Anim::default(),
			brush_bits: 0,
			owner,
		}
	}
}

/// A text label (`entity.addLabel(name)`): what scripts set on it, which the
/// renderer reads through the world scene.
#[derive(Clone)]
struct LabelData {
	/// Bytes, not necessarily UTF-8: the original draws a label one glyph per byte.
	/// Shared with the scenes a renderer reads.
	text: std::rc::Rc<[u8]>,
	visible: bool,
	/// ARGB (`Color`, set from a `color` object).
	color: u32,
	/// From the entity's position, in world units with y up (`Offset`).
	offset: (f64, f64),
	/// `BackgroundColor` (ARGB) and `BackgroundVisible`: the box behind its text.
	background_color: u32,
	background_visible: bool,
	/// `HAlign`, `VAlign`, `Size` and `Z`, kept as written: reading one crashes the
	/// original (`HAlign` probed 2026-10-14), so no script does.
	h_align: f64,
	v_align: f64,
	size: f64,
	z: f64,
	/// Its sort key from its entity's (a child `Text` node's own key, see
	/// [`draw_key::label`]).
	key_offset: i64,
}

impl Default for LabelData {
	fn default() -> Self {
		LabelData {
			text: std::rc::Rc::from([]),
			visible: false,
			color: 0xffff_ffff,
			offset: (0.0, 0.0),
			// A fresh one's, probed 2026-10-14.
			background_color: 0x6600_0000,
			background_visible: true,
			h_align: 0.0,
			v_align: 0.0,
			size: 0.0,
			z: 0.0,
			key_offset: draw_key::label(0),
		}
	}
}

/// One registered world entity: its native id, the instance, its tile coords (axial),
/// and its named sprite/label handles. Reached from any of its class levels' identities
/// via [`EntityMachine::by_identity`].
struct EntityRecord {
	id: i64,
	/// The script it was created from (to re-create it on load).
	path: String,
	/// The script object; let go once the entity dies (see [`release`]).
	entity: Option<SqStrongRef>,
	/// After its death, a script weak reference to the object, which goes null once
	/// nothing holds it: the slot is then free for a new entity.
	weak: Option<SqStrongRef>,
	/// Its class levels' identities, its keys in [`EntityMachine::by_identity`].
	identities: Vec<i64>,
	q: i64,
	r: i64,
	/// World pixel position (a tile centre until `setPos` moves it).
	pos: (f64, f64),
	/// `setRenderedTop`: true by default (parties); locations clear it in `onInit`.
	/// Decides which half of the spatial queries finds the entity (see `world_query`);
	/// where it's drawn is [`EntityRecord::in_details`].
	rendered_top: bool,
	/// In the scene's details layer (`World.spawnLocation`), drawn among the map's
	/// details; otherwise in the entities layer (`World.spawnEntity`), drawn over them
	/// (see [`draw_key`]).
	in_details: bool,
	/// Its sort key in its layer (the original's `+0x10`, see [`draw_key`]).
	key: i64,
	/// Multiplier on the radius it can be seen from (`get/setVisibility`, default 1.0).
	visibility: f32,
	visible: bool,
	discovered: bool,
	visible_in_fog_of_war: bool,
	ignore_collision: bool,
	important: bool,
	z_offset: i64,
	think: think::ThinkState,
	render: render::RenderState,
	faction: i64,
	/// Cleared by `die`/`fadeAndDie` (which are idempotent, like the original's).
	alive: bool,
	/// When a `fadeAndDie` lets it die (real-time ms).
	dies_at: Option<i64>,
	/// The portrait draws the sprites at their offsets (`setAlwaysApplySpriteOffset`).
	portrait_offsets: bool,
	sprites: slots::Slots,
	/// By name, shared with the scenes a renderer reads.
	labels: HashMap<std::rc::Rc<str>, SqStrongRef>,
}

/// Shared entity host state: the registry, the `this.new` capability, the stub classes,
/// the id counter, and the shared native method closures to inject onto each instance.
struct EntityMachine {
	instantiate: Instantiator,
	sprite_class: Option<SqClass<SpriteData>>,
	label_class: Option<SqClass<LabelData>>,
	/// Entity ids, shared with the battle's units (see `entity_ids`).
	ids: EntityIds,
	entities: Vec<EntityRecord>,
	/// Which scene `entities` is: counts the times they were all dropped at once (see
	/// [`EntityMachine::drop_entities`]). A record index kept across a call into the
	/// scripts is only good while this is unchanged (see [`scene_of`]).
	scene: u64,
	/// Every class-level identity of every entity → its record index in `entities`.
	by_identity: IdentityMap<usize>,
	/// Entity id → its record index in `entities` (`getEntityByID`); the living only.
	by_id: IdentityMap<usize>,
	/// The slots of dead entities, oldest first, to take for new ones once their script
	/// objects are gone.
	dead: Vec<usize>,
	/// Passes over the slots running scripts (think, sight): no slot is taken meanwhile.
	walking: u32,
	/// The natives injected into every entity (see `inject`).
	natives: Rc<Natives>,
	player_view: view::PlayerView,
	footprints: footprints::Footprints,
	thinkers: think::Thinkers,
	/// Resolves sprite brushes (set by the host before `install`).
	sprites: Sprites,
	/// The entities whose sprites may change on their own (see `moving_sprites`).
	moving: Moving<Owner>,
	/// The map and the vector class, as the natives read and make them (set by the host
	/// before any entity moves).
	world: Option<WorldAccess>,
}

/// What the entities' natives read the map with and make vectors from: the grid
/// directly and the `vec2f` class, as the original's natives use their C++ objects, not
/// the script-visible `World.getTile`, `World.worldToTile` and `createVec`.
#[derive(Clone)]
pub(crate) struct WorldAccess {
	pub(crate) grid: GridAccess,
	pub(crate) vec2f: VecClass,
}

impl WorldAccess {
	/// A new `vec2f` at `(x, y)`.
	fn vec(&self, vm: &SQVM, x: f64, y: f64) -> SqStrongRef {
		self.vec2f.instantiate(vm, crate::native::vec::Vec2f { x, y })
	}
}

/// The host's [`WorldAccess`], or an error naming `what` if it was never set.
fn world_access(m: &Rc<RefCell<EntityMachine>>, what: &str) -> Result<WorldAccess, String> {
	m.borrow().world.clone().ok_or_else(|| format!("{what}: the world grid isn't attached"))
}

impl EntityMachine {
	/// The live entities as query candidates, with their instances at the same indices.
	fn record(&self, identity: i64) -> Option<&EntityRecord> {
		self.by_identity.get(&identity).map(|&i| &self.entities[i])
	}
	fn record_mut(&mut self, identity: i64) -> Option<&mut EntityRecord> {
		let i = *self.by_identity.get(&identity)?;
		Some(&mut self.entities[i])
	}

	/// Forget every entity and thinker at once (a cleared scene, a load), running no
	/// script. Whatever a script callback was in the middle of (a think or sight pass,
	/// an entity's death or creation) sees a new [`scene`](Self::scene) when the
	/// callback returns, and leaves the records alone: its indices are the old scene's.
	fn drop_entities(&mut self) {
		self.entities.clear();
		self.by_identity.clear();
		self.by_id.clear();
		self.dead.clear();
		self.thinkers = think::Thinkers::default();
		self.scene += 1;
	}

	/// Entity `idx` as an [`Owner`] of sprites.
	fn owner(&self, idx: usize) -> Owner {
		(idx, self.entities[idx].id)
	}

	/// The live entity `owner` is.
	fn owner_record(&self, (idx, id): Owner) -> Option<&EntityRecord> {
		self.entities.get(idx).filter(|rec| rec.id == id && rec.alive)
	}
}

/// Whether the world scene is shown (`World.isVisible()`). The world state hides it
/// while a battle (or a loading screen) is up, and then the world scene doesn't run:
/// no entity thinks or is discovered. Probed (2026-10-14): during a battle started
/// from the map, with the world unpaused at speed 1, no world party ran `onUpdate`
/// in 900 frames. The original's scene update and render both check the scene's
/// flags first.
pub(super) fn scene_shown(vm: &SQVM) -> Result<bool, String> {
	let world = SqTable::root(vm).get::<SqStrongRef>("World").ok_or("World missing")?;
	Ok(world.call_method_ret::<bool, _>(vm, "isVisible", ())?.unwrap_or(true))
}

/// Which scene the entities are (see [`EntityMachine::scene`]). Code that keeps a record
/// index across a call into the scripts reads this before the call and again after it:
/// if a script emptied the world meanwhile (`World.clearScene()`, a load), the index is
/// void, or already another entity's.
fn scene_of(m: &Rc<RefCell<EntityMachine>>) -> u64 {
	m.borrow().scene
}

/// For a load creating the entity of script `path`: an error if its `hook` emptied the
/// world (scene `scene` is no more), since the record the load would go on filling went
/// with it.
fn still_loading(m: &Rc<RefCell<EntityMachine>>, scene: u64, path: &str, hook: &str) -> Result<(), String> {
	if scene_of(m) == scene {
		return Ok(());
	}
	Err(format!("load: {hook} of {path} emptied the world it was being loaded into"))
}

/// Ignore a "no method" error (an optional hook the entity didn't define), but
/// propagate a real error raised inside one that does.
fn ignore_missing(result: Result<(), String>) -> Result<(), String> {
	match result {
		Err(e) if e.starts_with("no method") => Ok(()),
		other => other,
	}
}

/// Inject the shared natives into `entity` (on its base class level, bound to the
/// leaf; see [`inject_natives`]) and register every level's identity against
/// `record_idx`.
fn inject_levels(
	machine: &Rc<RefCell<EntityMachine>>,
	vm: &SQVM,
	entity: &SqStrongRef,
	record_idx: usize,
) {
	let natives = machine.borrow().natives.clone();
	let Some(leaf) = entity.as_table(vm) else {
		return;
	};
	for identity in inject_natives(vm, &leaf, &natives) {
		let mut m = machine.borrow_mut();
		m.by_identity.insert(identity, record_idx);
		m.entities[record_idx].identities.push(identity);
	}
}

/// Instantiate `path` (runs `create()`) as entity `id` at axial `(q, r)`, and inject
/// the native methods (base class level, bound to the leaf). Returns the instance and
/// its record index. Runs no other script.
fn create_entity(
	machine: &Rc<RefCell<EntityMachine>>,
	vm: &SQVM,
	path: &str,
	id: i64,
	q: i64,
	r: i64,
) -> Result<(SqStrongRef, usize), String> {
	let instantiate = machine.borrow().instantiate.clone();
	let entity = instantiate(vm, path)?;
	let free = free_slot(machine, vm);
	let record_idx = {
		let mut m = machine.borrow_mut();
		let idx = free.unwrap_or(m.entities.len());
		m.by_id.insert(id, idx);
		let record = EntityRecord {
			id,
			path: path.to_string(),
			entity: Some(entity.clone()),
			weak: None,
			identities: Vec::new(),
			q,
			r,
			pos: world_layout::tile_pos(q, world_layout::square_row(q, r)),
			// The original's constructor defaults.
			rendered_top: true,
			in_details: false,
			key: draw_key::spawned(world_layout::tile_pos(q, world_layout::square_row(q, r)).1),
			visibility: 1.0,
			visible: true,
			discovered: false,
			visible_in_fog_of_war: false,
			ignore_collision: false,
			important: false,
			z_offset: 0,
			think: think::ThinkState::default(),
			render: render::RenderState::default(),
			faction: 0, // Neutral until settlement.onBuild/addFaction assigns one
			alive: true,
			dies_at: None,
			portrait_offsets: false,
			sprites: slots::Slots::default(),
			labels: HashMap::new(),
		};
		match free {
			Some(i) => m.entities[i] = record,
			None => m.entities.push(record),
		}
		crate::native::world_scene_changes::note();
		idx
	};
	inject_levels(machine, vm, &entity, record_idx);
	Ok((entity, record_idx))
}

/// How many dead slots a new entity looks at for one to take.
const SLOTS_LOOKED_AT: usize = 16;

/// A dead entity's slot whose script object is gone, for a new entity, cleared of what
/// pointed at it (its identity keys, thinker entries). None during a pass over the
/// slots (think, sight), which holds them.
fn free_slot(m: &Rc<RefCell<EntityMachine>>, vm: &SQVM) -> Option<usize> {
	let candidates: Vec<(usize, Option<SqStrongRef>)> = {
		let machine = m.borrow();
		if machine.walking > 0 {
			return None;
		}
		machine.dead.iter().take(SLOTS_LOOKED_AT).map(|&i| (i, machine.entities[i].weak.clone())).collect()
	};
	let found = candidates.iter().position(|(_, weak)| weak.as_ref().is_none_or(|w| w.weak_is_gone(vm)));
	let mut machine = m.borrow_mut();
	let Some(pos) = found else {
		// All held still (a contract's reference, say): look at others next time.
		let n = candidates.len().min(machine.dead.len());
		machine.dead.rotate_left(n);
		return None;
	};
	let idx = machine.dead.remove(pos);
	let machine = &mut *machine;
	for identity in std::mem::take(&mut machine.entities[idx].identities) {
		if machine.by_identity.get(&identity) == Some(&idx) {
			machine.by_identity.remove(&identity);
		}
	}
	machine.thinkers.forget(idx);
	Some(idx)
}

/// A dead entity lets go of its script object. Its record stays, sprites and labels
/// too, while scripts may still hold the object and call its natives (which find it
/// dead), with a weak reference that tells when the object is gone and the slot free.
fn release(m: &Rc<RefCell<EntityMachine>>, vm: &SQVM, idx: usize) {
	let mut machine = m.borrow_mut();
	let rec = &mut machine.entities[idx];
	let Some(entity) = rec.entity.take() else { return };
	rec.weak = Some(entity.downgrade(vm));
	let id = rec.id;
	if machine.by_id.get(&id) == Some(&idx) {
		machine.by_id.remove(&id);
	}
	machine.dead.push(idx);
}

/// Spawn a new entity of `path` at axial `(q, r)`: create it with the next id, then run
/// `onInit` + `onAfterInit`. No machine borrow is held across the script-running calls
/// (they re-enter the host).
fn spawn(
	machine: &Rc<RefCell<EntityMachine>>,
	vm: &SQVM,
	path: &str,
	q: i64,
	r: i64,
	occupy: bool,
) -> Result<SqStrongRef, String> {
	// The original's integers are 32 bits wide, and so are its tile coordinates: ones
	// beyond that have no counterpart there, and name no tile on any map. Refused
	// before anything is made, they also keep the axial-to-square sums below in range.
	if i32::try_from(q).is_err() || i32::try_from(r).is_err() {
		return Err(format!("spawn: tile coordinates ({q}, {r}) are beyond the 32-bit range of tile coordinates"));
	}
	let id = machine.borrow().ids.next();
	let (entity, idx) = create_entity(machine, vm, path, id, q, r)?;
	// A location goes in the scene's details layer, a party in its entities layer
	// (`0x4f0260`, `0x4f0170`).
	machine.borrow_mut().entities[idx].in_details = occupy;
	// Like the original, a spawned location occupies its tile (cleared again by the
	// script's `onFinish` when it dies); a spawned party does not (probed 2026-10-13).
	if occupy {
		set_tile_occupied(vm, q, r, true)?;
	}
	entity.call_method(vm, "onInit", ())?;
	ignore_missing(entity.call_method(vm, "onAfterInit", ()))?;
	Ok(entity)
}

/// Kill entity `idx`: it stops being alive, then its script `onFinish` (which frees its
/// tile and unregisters it from the managers) runs, once. Verified against the original.
/// An `onFinish` that empties the world has dropped the record with the rest.
fn kill(m: &Rc<RefCell<EntityMachine>>, vm: &SQVM, idx: usize) -> Result<(), String> {
	let (entity, scene) = {
		let mut machine = m.borrow_mut();
		let scene = machine.scene;
		let rec = &mut machine.entities[idx];
		if !rec.alive {
			return Ok(());
		}
		rec.alive = false;
		crate::native::world_scene_changes::note();
		(rec.entity.clone(), scene)
	};
	let Some(entity) = entity else { return Ok(()) };
	let finished = ignore_missing(entity.call_method(vm, "onFinish", ()));
	if scene_of(m) == scene {
		release(m, vm, idx);
	}
	finished
}

/// Kill entity `idx` if its `fadeAndDie` delay has run out by real time `now` (ms).
/// Returns whether it is dead. Its `onFinish` may have emptied the world: a caller that
/// goes on to use `idx` checks [`scene_of`] first.
fn reap(m: &Rc<RefCell<EntityMachine>>, vm: &SQVM, idx: usize, now: i64) -> Result<bool, String> {
	let due = {
		let machine = m.borrow();
		let rec = &machine.entities[idx];
		if !rec.alive {
			return Ok(true);
		}
		rec.dies_at.is_some_and(|t| now >= t)
	};
	if due {
		kill(m, vm, idx)?;
	}
	Ok(due)
}

/// The `X`/`Y` of the `vec2f` handed to `native` (see [`crate::native::vec::position`]).
fn vec_xy(vm: &SQVM, v: &SqStrongRef, native: &str) -> Result<(f64, f64), String> {
	crate::native::vec::position(vm, v, native)
}

/// A script array of the entities at `hits` (indices into `refs`).
/// The hits of a spatial query (indices into `records`) as a script array.
fn entity_array(vm: &SQVM, records: &[EntityRecord], hits: Vec<usize>) -> SqStrongRef {
	let mut arr = SqArray::new(vm);
	for i in hits {
		arr.push(records[i].entity.clone());
	}
	arr.to_strong()
}

impl QueryEntity for EntityRecord {
	fn id(&self) -> i64 {
		self.id
	}
	fn pos(&self) -> (f64, f64) {
		self.pos
	}
	fn rendered_top(&self) -> bool {
		self.rendered_top
	}
	fn tile(&self) -> (i64, i64) {
		(self.q, self.r)
	}
	fn visibility(&self) -> f32 {
		self.visibility
	}
	fn alive(&self) -> bool {
		self.alive
	}
}

/// `World.getTile(q, r).IsOccupied = occupied`.
fn set_tile_occupied(vm: &SQVM, q: i64, r: i64, occupied: bool) -> Result<(), String> {
	let world = SqTable::root(vm)
		.get::<SqStrongRef>("World")
		.ok_or("World table missing")?;
	let tile = world
		.call_method_ret::<SqStrongRef, _>(vm, "getTile", (q, r))?
		.ok_or("spawnLocation: no tile at the entity's coords")?;
	tile.set_member(vm, "IsOccupied", occupied)
}

impl SpriteState for SpriteData {
	fn color(&self) -> &SpriteColor {
		&self.color
	}
	fn color_mut(&mut self) -> &mut SpriteColor {
		&mut self.color
	}
	fn anim(&self) -> &Anim {
		&self.anim
	}
	fn anim_mut(&mut self) -> &mut Anim {
		&mut self.anim
	}
	fn spin(&self) -> &Spin {
		&self.spin
	}
	fn spin_mut(&mut self) -> &mut Spin {
		&mut self.spin
	}
	fn brush(&self) -> &str {
		&self.brush
	}
	fn store_brush(&mut self, sprites: &Sprites, brush: String) {
		self.brush_bits = sprites.brush_bits(&brush, self.brush_bits);
		self.brush = sprites.name(&brush);
	}
	fn set_offset(&mut self, x: f64, y: f64) {
		self.offset = (x, y);
	}
	fn num(&self, n: Num) -> f64 {
		match n {
			Num::Scale => self.scale,
			Num::Rotation => f64::from(self.rotation),
			Num::Saturation => self.saturation,
			Num::HighlightFactor => self.highlight_factor,
		}
	}
	fn set_num(&mut self, n: Num, v: f64) {
		match n {
			Num::Scale => self.scale = v,
			Num::Rotation => self.rotation = v as f32,
			Num::Saturation => self.saturation = v,
			Num::HighlightFactor => self.highlight_factor = v,
		}
	}
	fn flag(&self, f: Flag) -> bool {
		match f {
			Flag::Visible => self.visible,
			Flag::Flipped => self.flipped,
			Flag::IgnoreAmbientColor => self.ignore_ambient,
			Flag::IgnoreCameraFlip => self.ignore_camera_flip,
		}
	}
	fn set_flag(&mut self, f: Flag, on: bool) {
		match f {
			Flag::Visible => self.visible = on,
			Flag::Flipped => self.flipped = on,
			Flag::IgnoreAmbientColor => self.ignore_ambient = on,
			Flag::IgnoreCameraFlip => self.ignore_camera_flip = on,
		}
	}
	fn highlight(&self) -> u32 {
		self.highlight
	}
	fn set_highlight(&mut self, argb: u32) {
		self.highlight = argb;
	}
}

impl SpriteHandle for SpriteData {
	fn with<R>(&self, f: impl FnOnce(&dyn SpriteState) -> R) -> R {
		f(self)
	}
	fn with_mut<R>(&mut self, f: impl FnOnce(&mut dyn SpriteState) -> R) -> R {
		// Every member that sets something on the sprite (see `world_scene_changes`).
		crate::native::world_scene_changes::note();
		f(self)
	}
}

/// Build the sprite class `addSprite` hands out (see `sprite_class`): a sprite that may
/// change on its own now notes its entity on `moving`.
fn build_sprite_class(vm: &mut SQVM, sprites: &Sprites, moving: &Moving<Owner>) -> SqClass<SpriteData> {
	let b = ClassBuilder::<SpriteData>::new("WorldEntitySprite");
	let moving = moving.clone();
	let note: Rc<dyn Fn(&SpriteData)> = Rc::new(move |s: &SpriteData| {
		if let (Some(owner), true) = (s.owner, s.may_move()) {
			moving.note(owner);
		}
	});
	sprite_class::members(b, Kind { sprites: sprites.clone(), battle: false, moving: Some(note) }).build(vm)
}

/// `set` on a label, noted as a change to the world scene (see `world_scene_changes`).
fn noted<V>(set: impl Fn(&mut LabelData, V)) -> impl Fn(&mut LabelData, V) {
	move |l, v| {
		crate::native::world_scene_changes::note();
		set(l, v)
	}
}

/// [`noted`] for a setter that may fail.
fn noted_obj(
	set: impl Fn(&mut LabelData, &SQVM, SqStrongRef) -> Result<(), String>,
) -> impl Fn(&mut LabelData, &SQVM, SqStrongRef) -> Result<(), String> {
	move |l, vm, v| {
		crate::native::world_scene_changes::note();
		set(l, vm, v)
	}
}

/// Build the inert label stub class returned by `addLabel`.
fn build_label_class(vm: &mut SQVM) -> SqClass<LabelData> {
	ClassBuilder::<LabelData>::new("WorldEntityLabel")
		.property(
			"Text",
			|l: &LabelData| SqBytes(l.text.to_vec()),
			noted(|l: &mut LabelData, v: SqBytes| l.text = v.0.into()),
		)
		.property(
			"Visible",
			|l: &LabelData| l.visible,
			noted(|l: &mut LabelData, v: bool| l.visible = v),
		)
		.property_obj_rw(
			"Color",
			|l: &LabelData, vm: &SQVM| super::color::color_object(vm, l.color),
			noted_obj(|l: &mut LabelData, vm: &SQVM, v: SqStrongRef| {
				l.color = super::color::color_argb(vm, &v).ok_or("Color: not a color")?;
				Ok(())
			}),
		)
		.property_obj_rw(
			"Offset",
			|l: &LabelData, vm: &SQVM| {
				let create = SqTable::root(vm).get::<SqStrongRef>("createVec")?;
				create.call_ret::<SqStrongRef, _>(vm, l.offset).ok().flatten()
			},
			noted_obj(|l: &mut LabelData, vm: &SQVM, v: SqStrongRef| {
				l.offset = vec_xy(vm, &v, "Offset")?;
				Ok(())
			}),
		)
		.property_obj_rw(
			"BackgroundColor",
			|l: &LabelData, vm: &SQVM| super::color::color_object(vm, l.background_color),
			noted_obj(|l: &mut LabelData, vm: &SQVM, v: SqStrongRef| {
				l.background_color = super::color::color_argb(vm, &v).ok_or("BackgroundColor: not a color")?;
				Ok(())
			}),
		)
		.property("BackgroundVisible", |l: &LabelData| l.background_visible, noted(|l: &mut LabelData, v: bool| {
			l.background_visible = v
		}))
		.property("HAlign", |l: &LabelData| l.h_align, noted(|l: &mut LabelData, v: f64| l.h_align = v))
		.property("VAlign", |l: &LabelData| l.v_align, noted(|l: &mut LabelData, v: f64| l.v_align = v))
		.property("Size", |l: &LabelData| l.size, noted(|l: &mut LabelData, v: f64| l.size = v))
		.property("Z", |l: &LabelData| l.z, noted(|l: &mut LabelData, v: f64| l.z = v))
		.build(vm)
}

/// The native World-entity subsystem (`World.spawnLocation` + injected entity methods).
#[derive(Clone)]
pub struct WorldEntities {
	machine: Rc<RefCell<EntityMachine>>,
	hover: hover::Hover,
}

impl WorldEntities {
	/// Create the subsystem. `instantiate` is the `this.new` capability (from
	/// [`ModuleSystem::instantiator`](crate::ModuleSystem::instantiator)).
	pub fn new(instantiate: Instantiator) -> Self {
		WorldEntities {
			hover: hover::Hover::default(),
			machine: Rc::new(RefCell::new(EntityMachine {
				instantiate,
				sprite_class: None,
				label_class: None,
				ids: EntityIds::default(),
				entities: Vec::new(),
				scene: 0,
				by_identity: IdentityMap::default(),
				by_id: IdentityMap::default(),
				dead: Vec::new(),
				walking: 0,
				natives: Rc::default(),
				player_view: view::PlayerView::default(),
				footprints: footprints::Footprints::default(),
				thinkers: think::Thinkers::default(),
				sprites: Sprites::default(),
				moving: Moving::default(),
				world: None,
			})),
		}
	}

	/// Use `sprites` to resolve sprite brushes. Call before [`install`](Self::install).
	/// The entity id counter, to share with the battle's units.
	pub fn ids(&self) -> EntityIds {
		self.machine.borrow().ids.clone()
	}

	/// Read the map from `grid` and make vectors of `vec2f` (see [`WorldAccess`]). Call
	/// before any entity moves.
	pub(crate) fn set_world(&self, grid: GridAccess, vec2f: VecClass) {
		self.machine.borrow_mut().world = Some(WorldAccess { grid, vec2f });
	}

	pub fn set_sprites(&self, sprites: Sprites) {
		self.machine.borrow_mut().sprites = sprites;
	}

	/// Build the stub classes + the shared entity methods, and register
	/// `World.spawnLocation` (2-arg `coords` and 3-arg `x,y` overloads). Call once with
	/// `&mut SQVM`, after the `World` table + grid natives exist.
	pub fn install(&self, vm: &mut SQVM) {
		let (sprites, moving) = {
			let m = self.machine.borrow();
			(m.sprites.clone(), m.moving.clone())
		};
		self.machine.borrow_mut().sprite_class = Some(build_sprite_class(vm, &sprites, &moving));
		self.machine.borrow_mut().label_class = Some(build_label_class(vm));

		// --- injected entity methods (each recovers its record via this_identity) ---
		let get_id = {
			let m = self.machine.clone();
			vm.make_closure(move |vm: &SQVM| -> i64 {
				m.borrow().record(vm.this_identity()).map_or(0, |r| r.id)
			})
		};
		// getTile: the tile at the entity's axial coords, as `World.getTile(q, r)` gives it.
		let get_tile = {
			let m = self.machine.clone();
			vm.make_closure(move |vm: &SQVM| -> Result<Option<SqStrongRef>, String> {
				let (q, r) = m
					.borrow()
					.record(vm.this_identity())
					.map(|rec| (rec.q, rec.r))
					.ok_or("getTile: entity not registered")?;
				Ok(world_access(&m, "getTile")?.grid.tile(vm, q, r))
			})
		};
		// setPos(vec): move to a world pixel position; the entity's tile follows.
		let set_pos = {
			let m = self.machine.clone();
			vm.make_closure(move |vm: &SQVM, Position(x, y): Position| -> Result<(), String> {
				let world = world_access(&m, "setPos")?;
				let xy = (x, y);
				let (q, r) = world.grid.world_to_tile(xy.0, xy.1);
				if let Some(rec) = m.borrow_mut().record_mut(vm.this_identity()) {
					draw_key::set_pos(rec, xy, (q, r));
				}
				Ok(())
			})
		};
		// getRelativePos: the position as stored (0x49c710), which for a world entity is
		// its world position, as getPos.
		let get_relative_pos = {
			let m = self.machine.clone();
			vm.make_closure(move |vm: &SQVM| -> Result<Option<SqStrongRef>, String> {
				let (x, y) = m.borrow().record(vm.this_identity()).map_or((0.0, 0.0), |rec| rec.pos);
				Ok(Some(world_access(&m, "getRelativePos")?.vec(vm, x, y)))
			})
		};
		// getPos: the entity's world pixel position.
		let get_pos = {
			let m = self.machine.clone();
			vm.make_closure(move |vm: &SQVM| -> Result<Option<SqStrongRef>, String> {
				let (x, y) = m
					.borrow()
					.record(vm.this_identity())
					.map(|rec| rec.pos)
					.ok_or("getPos: entity not registered")?;
				Ok(Some(world_access(&m, "getPos")?.vec(vm, x, y)))
			})
		};
		// addSprite(name): a new sprite on top of the others; a name already there gets
		// that sprite back, with the original's warning (0x4a7dc0, `sprite_slots::warn_exists`).
		let add_sprite = {
			let m = self.machine.clone();
			vm.make_closure(move |vm: &SQVM, name: String| -> Option<SqStrongRef> {
				sprites::add(&m, vm, name, false)
			})
		};
		let get_sprite = {
			let m = self.machine.clone();
			vm.make_closure(move |vm: &SQVM, name: &str| -> Option<SqStrongRef> {
				m.borrow()
					.record(vm.this_identity())
					.and_then(|rec| rec.sprites.get(name).cloned())
			})
		};
		let has_sprite = {
			let m = self.machine.clone();
			vm.make_closure(move |vm: &SQVM, name: &str| -> bool {
				m.borrow()
					.record(vm.this_identity())
					.is_some_and(|rec| rec.sprites.contains_key(name))
			})
		};
		let add_label = {
			let m = self.machine.clone();
			vm.make_closure(move |vm: &SQVM, name: String| -> Option<SqStrongRef> {
				let class = m.borrow().label_class.clone()?;
				// The original's label is a scene entity (a child `Text`), which takes an id.
				m.borrow().ids.next();
				let z_offset = m.borrow().record(vm.this_identity()).map_or(0, |rec| rec.z_offset);
				let label = class.instantiate(vm, LabelData { key_offset: draw_key::label(z_offset), ..LabelData::default() });
				if let Some(rec) = m.borrow_mut().record_mut(vm.this_identity()) {
					rec.labels.insert(name.into(), label.clone());
				}
				crate::native::world_scene_changes::note();
				Some(label)
			})
		};
		let get_label = {
			let m = self.machine.clone();
			vm.make_closure(move |vm: &SQVM, name: &str| -> Option<SqStrongRef> {
				m.borrow()
					.record(vm.this_identity())
					.and_then(|rec| rec.labels.get(name).cloned())
			})
		};
		let has_label = {
			let m = self.machine.clone();
			vm.make_closure(move |vm: &SQVM, name: &str| -> bool {
				m.borrow()
					.record(vm.this_identity())
					.is_some_and(|rec| rec.labels.contains_key(name))
			})
		};
		// Faction: getFaction is native; script setFaction calls native setFactionEx
		// then updatePlayerRelation. 0 == Neutral until a faction is assigned.
		let get_faction = {
			let m = self.machine.clone();
			vm.make_closure(move |vm: &SQVM| -> i64 {
				m.borrow().record(vm.this_identity()).map_or(0, |r| r.faction)
			})
		};
		let set_faction_ex = {
			let m = self.machine.clone();
			vm.make_closure(move |vm: &SQVM, faction: i64| {
				if let Some(rec) = m.borrow_mut().record_mut(vm.this_identity()) {
					rec.faction = faction;
				}
			})
		};
		let remove_label = {
			let m = self.machine.clone();
			vm.make_closure(move |vm: &SQVM, name: &str| {
				if let Some(rec) = m.borrow_mut().record_mut(vm.this_identity()) {
					rec.labels.remove(name);
				}
				crate::native::world_scene_changes::note();
			})
		};
		let remove_all_labels = {
			let m = self.machine.clone();
			vm.make_closure(move |vm: &SQVM| {
				if let Some(rec) = m.borrow_mut().record_mut(vm.this_identity()) {
					rec.labels.clear();
				}
				crate::native::world_scene_changes::note();
			})
		};

		let mut methods: Vec<(&'static str, SqStrongRef)> = vec![
			("getID", get_id),
			("getTile", get_tile),
			("getPos", get_pos),
			("getRelativePos", get_relative_pos),
			("setPos", set_pos),
			("addSprite", add_sprite),
			("getSprite", get_sprite),
			("hasSprite", has_sprite),
			("addLabel", add_label),
			("getLabel", get_label),
			("hasLabel", has_label),
			("getFaction", get_faction),
			("setFactionEx", set_faction_ex),
		];
		// die / fadeAndDie: run the entity's script `onFinish` (which marks it dead,
		// frees its tile and unregisters it from the managers) once; later calls are
		// no-ops. Verified against the original (2026-10-13). Rendering has no fade.
		let die = {
			let m = self.machine.clone();
			vm.make_closure(move |vm: &SQVM| -> Result<(), String> {
				let idx = m.borrow().by_identity.get(&vm.this_identity()).copied();
				idx.map_or(Ok(()), |idx| kill(&m, vm, idx))
			})
		};
		// fadeAndDie(): the original fades the entity's sprites out over 500 ms and lets
		// it die 500 ms of real time later (from the next think or render pass after
		// that; `0x4e90c0`); until then it is still alive and found by queries. Later
		// calls don't extend the delay.
		let fade_and_die = {
			let m = self.machine.clone();
			vm.make_closure(move |vm: &SQVM| -> Result<(), String> {
				let now = render::real_time_ms(vm)?;
				let idx = {
					let mut machine = m.borrow_mut();
					let idx = machine.by_identity.get(&vm.this_identity()).copied();
					let rec = idx.and_then(|i| machine.entities.get_mut(i)).filter(|r| r.alive && r.dies_at.is_none());
					rec.map(|r| r.dies_at = Some(now + 500)).and(idx)
				};
				if let Some(idx) = idx {
					render::fade_sprites(&m, vm, idx, render::Fade::Out(500), now as f32 * 0.001);
				}
				Ok(())
			})
		};
		// fadeIn(ms), fadeOut(ms), setAlpha(alpha): to every sprite (`0x4a9930`,
		// `0x4a99c0`, `0x4a9ac0`), on real time.
		let entity_fade = |make: fn(i64) -> render::Fade| {
			let m = self.machine.clone();
			move |vm: &SQVM, value: Number| -> Result<(), String> {
				let idx = m.borrow().by_identity.get(&vm.this_identity()).copied();
				if let Some(idx) = idx {
					let now = render::real_time_ms(vm)? as f32 * 0.001;
					render::fade_sprites(&m, vm, idx, make(value.0 as i64), now);
				}
				Ok(())
			}
		};
		let fade_in = vm.make_closure(entity_fade(render::Fade::In));
		let fade_out = vm.make_closure(entity_fade(render::Fade::Out));
		let set_alpha = vm.make_closure(entity_fade(render::Fade::Alpha));
		methods.extend(view::entity_methods(&self.machine, vm));
		methods.extend(think::entity_methods(&self.machine, vm));
		methods.extend(movement::entity_methods(&self.machine, vm));
		methods.extend(sprites::entity_methods(&self.machine, vm));
		methods.push(("removeLabel", remove_label));
		methods.push(("removeAllLabels", remove_all_labels));
		methods.push(("isInitialized", vm.make_closure(|| true)));
		methods.push(("isStoringColor", vm.make_closure(|| {
			crate::native::stubs::note("World entity.isStoringColor");
			false
		})));
		methods.push(("die", die));
		methods.push(("fadeAndDie", fade_and_die));
		methods.push(("fadeIn", fade_in));
		methods.push(("fadeOut", fade_out));
		methods.push(("setAlpha", set_alpha));
		// Render-only natives.
		for name in [
			"setZ",
			"fadeTo",
			"fadeToStoredColors",
			"setSpriteOcclusion",
			"moveSpriteOffset",
			"moveSpriteScale",
			"setRenderCallbackEnabled",
		] {
			methods.push((name, crate::native::stubs::closure(vm, crate::native::stubs::name(format!("World entity.{name}")))));
		}
		// One-arity Sqrat overloads in the original; render-only here.
		for (name, key) in [
			("storeSpriteColors", "__sqrat_ol_ storeSpriteColors_0"),
			("restoreSpriteColors", "__sqrat_ol_ restoreSpriteColors_0"),
		] {
			let leaf = crate::native::stubs::closure(vm, crate::native::stubs::name(format!("World entity.{name}")));
			methods.extend(single_overload(vm, name, key, leaf));
		}
		self.machine.borrow_mut().natives = Rc::new(Natives::new(methods));

		// --- World.spawnLocation / World.spawnEntity: Sqrat overloads (script, at the tile
		// under the mouse (see `hover`) / script, coords / script, x, y). Locations occupy
		// their tile, parties don't.
		let mut slots: Vec<(String, SqStrongRef)> = Vec::new();
		for (name, occupy) in [("spawnLocation", true), ("spawnEntity", false)] {
			let spawn_1 = {
				let m = self.machine.clone();
				let hover = self.hover.clone();
				vm.make_closure(move |vm: &SQVM, path: &str| -> Result<SqStrongRef, String> {
					// The original reads the tile without a check (a crash before the
					// pointer has been over the map).
					let (q, r) = hover.tile().ok_or("spawn: the mouse hasn't been over the map")?;
					spawn(&m, vm, path, q, r, occupy)
				})
			};
			let spawn_2 = {
				let m = self.machine.clone();
				vm.make_closure(
					move |vm: &SQVM, path: &str, TileCoords(q, r): TileCoords| -> Result<SqStrongRef, String> {
						spawn(&m, vm, path, q, r, occupy)
					},
				)
			};
			let spawn_3 = {
				let m = self.machine.clone();
				vm.make_closure(
					move |vm: &SQVM, path: &str, x: i64, y: i64| -> Result<SqStrongRef, String> {
						spawn(&m, vm, path, x, y, occupy)
					},
				)
			};
			let dispatch = make_dispatcher(vm, name);
			slots.push((overload_key(name, 1), spawn_1));
			slots.push((overload_key(name, 2), spawn_2));
			slots.push((overload_key(name, 3), spawn_3));
			slots.push((name.to_string(), dispatch));
		}
		// World spatial queries and id lookup over the live entities.
		let all_at_pos = {
			let m = self.machine.clone();
			vm.make_closure(move |vm: &SQVM, Position(x, y): Position, radius: Number| -> SqStrongRef {
				let machine = m.borrow();
				entity_array(vm, &machine.entities, world_query::all_at_pos((x, y), radius.0, &machine.entities))
			})
		};
		let all_and_one_location_at_pos = {
			let m = self.machine.clone();
			vm.make_closure(
				move |vm: &SQVM, Position(x, y): Position, radius: Number| -> Result<SqStrongRef, String> {
					let center = (x, y);
					let tile = world_access(&m, "getAllEntitiesAndOneLocationAtPos")?.grid.world_to_tile(x, y);
					let machine = m.borrow();
					let hits = world_query::all_and_one_location_at_pos(center, radius.0, tile, &machine.entities);
					Ok(entity_array(vm, &machine.entities, hits))
				},
			)
		};
		let all_visible_at_pos = {
			let m = self.machine.clone();
			vm.make_closure(move |vm: &SQVM, Position(x, y): Position, radius: Number| -> SqStrongRef {
				let machine = m.borrow();
				let hits = world_query::all_visible_at_pos((x, y), radius.0, &machine.entities);
				entity_array(vm, &machine.entities, hits)
			})
		};
		// getPlayerEntity(): the first entity by id in the player's faction (from the
		// original's disassembly).
		let get_player_entity = {
			let m = self.machine.clone();
			vm.make_closure(move || -> Option<SqStrongRef> {
				let machine = m.borrow();
				machine
					.entities
					.iter()
					.filter(|rec| rec.alive && rec.faction == 1)
					.min_by_key(|rec| rec.id)
					.and_then(|rec| rec.entity.clone())
			})
		};
		let get_entity_at_tile = {
			let m = self.machine.clone();
			vm.make_closure(move |TileCoords(q, r): TileCoords| -> Option<SqStrongRef> {
				let machine = m.borrow();
				world_query::entity_at_tile((q, r), &machine.entities).and_then(|i| machine.entities[i].entity.clone())
			})
		};
		let get_entity_by_id = {
			let m = self.machine.clone();
			// Vanilla's found-loot tooltip asks for the entity of a null id: none.
			vm.make_closure(move |id: Option<i64>| -> Option<SqStrongRef> {
				let id = id?;
				let machine = m.borrow();
				let rec = &machine.entities[*machine.by_id.get(&id)?];
				rec.alive.then(|| rec.entity.clone()).flatten()
			})
		};
		slots.push(("getAllEntitiesAtPos".to_string(), all_at_pos));
		// getEntityAtPos(pos) or (x, y): Sqrat overloads over the entity layer's point
		// query (radius 4, `0x4f2ae0`/`0x4f2c20`). That query (`0x55cb60`) only matches an
		// entity when an edge of its rect lies within 4 of the point on each axis, and
		// no point near the company ever matched (probed 2026-10-14: 2 x 11,817 points
		// around it, at campaign start and 1.5 s later). Nothing in the game or the
		// installed mods calls it. Always null here.
		slots.push((overload_key("getEntityAtPos", 1), vm.make_closure(|_pos: Position| -> Option<SqStrongRef> { None })));
		slots.push((
			overload_key("getEntityAtPos", 2),
			vm.make_closure(|_x: Number, _y: Number| -> Option<SqStrongRef> { None }),
		));
		slots.push(("getEntityAtPos".to_string(), make_dispatcher(vm, "getEntityAtPos")));
		slots.push(("getAllEntitiesAndOneLocationAtPos".to_string(), all_and_one_location_at_pos));
		slots.push(("getEntityByID".to_string(), get_entity_by_id));
		slots.push(("getEntityAtTile".to_string(), get_entity_at_tile));
		slots.push(("getPlayerEntity".to_string(), get_player_entity));
		slots.push(("getAllEntitiesVisibleAtPos".to_string(), all_visible_at_pos));
		slots.extend(view::world_methods(&self.machine, vm));
		slots.extend(render::world_methods(&self.machine, vm));
		slots.extend(footprints::world_methods(&self.machine, vm));

		let mut world = SqTable::root(vm)
			.get::<SqTable>("World")
			.expect("World table must be installed before WorldEntities");
		for (key, closure) in slots {
			world.set(&key, closure);
		}
	}

	/// The per-frame think pass (see [`think`]), for the world scene's update. The
	/// returned hook shares this host's state.
	pub fn scene_update_hook(&self) -> impl Fn(&SQVM) -> Result<(), String> + 'static {
		let m = self.machine.clone();
		move |vm: &SQVM| think::run_pass(&m, vm)
	}

	/// The world entities' share of a save (see [`persist`]).
	pub(crate) fn save_part(&self) -> Rc<dyn crate::native::save::SavePart> {
		Rc::new(persist::EntitiesPart(self.machine.clone()))
	}

	/// The per-frame render pass (see [`render`]): which entities the player discovers.
	/// The world's own mouse listener (see [`hover`]): keeps the tile under the pointer,
	/// read through `camera` on a map of the size `dims` gives.
	pub(crate) fn mouse_listener(
		&self,
		camera: crate::native::world_camera::WorldCamera,
		dims: impl Fn() -> (i64, i64) + 'static,
	) -> impl Fn(&SQVM, &crate::input_events::MouseInput) -> Result<(), String> + 'static {
		let hover = self.hover.clone();
		move |vm, input| {
			hover.on_mouse(vm, &camera, dims(), input);
			Ok(())
		}
	}

	pub fn scene_render_hook(&self) -> impl Fn(&SQVM) -> Result<(), String> + 'static {
		let m = self.machine.clone();
		move |vm: &SQVM| render::run_pass(&m, vm)
	}

	/// Number of entity slots, the living and the dead not yet taken over (host/test
	/// inspection).
	pub fn count(&self) -> usize {
		self.machine.borrow().entities.len()
	}

	/// Whether the world holds entities (a campaign), for a host hook that outlives this
	/// borrow.
	pub(crate) fn populated_reader(&self) -> impl Fn() -> bool + 'static {
		let m = self.machine.clone();
		move || !m.borrow().entities.is_empty()
	}

	/// Number of registered thinkers (host/test inspection).
	pub fn thinker_count(&self) -> usize {
		self.machine.borrow().thinkers.len()
	}

	/// The footprints drawn now: none unless `ShowTracking` is on (`0x4e49a0`).
	pub(crate) fn scene_footprints(&self, vm: &SQVM) -> Vec<crate::scene::SceneFootprint> {
		if !Self::tracking(vm) {
			return Vec::new();
		}
		let now = footprints::virtual_time(vm);
		let mut m = self.machine.borrow_mut();
		m.footprints.expire(now);
		let view = &m.player_view;
		let (pos, vision) = ((view.pos.0 as f32, view.pos.1 as f32), view.vision_radius);
		m.footprints
			.drawn(now, pos, vision)
			.into_iter()
			.map(|(f, alpha)| crate::scene::SceneFootprint {
				brush: f.brush,
				pos: f.pos,
				scale: f.scale,
				alpha,
			})
			.collect()
	}

	/// Whether footprints show: the gameplay setting `ShowTracking`.
	pub(crate) fn tracking(vm: &SQVM) -> bool {
		SqTable::root(vm)
			.get::<SqStrongRef>("Settings")
			.and_then(|s| s.call_method_ret::<SqStrongRef, _>(vm, "getTempGameplaySettings", ()).ok().flatten())
			.and_then(|t| t.get_member::<bool>(vm, "ShowTracking"))
			.unwrap_or(true)
	}

	/// Turn the live entities' sprites that have a torque to virtual time `now`, in
	/// seconds (see `spin`), and step their animations to virtual millisecond `now_ms`
	/// (see `sprite_anim`): those of the entities noted as moving (see
	/// `moving_sprites`), which are forgotten once none of their sprites may change or
	/// they die.
	pub(crate) fn turn(&self, vm: &SQVM, now: f32, now_ms: u32) {
		let m = self.machine.borrow();
		let Some(class) = m.sprite_class.clone() else { return };
		m.moving.retain(|owner| {
			let Some(rec) = m.owner_record(owner) else { return false };
			let mut moves = false;
			for (_, handle) in rec.sprites.iter() {
				class.with_payload(vm, handle, |s| {
					if s.turns() {
						let before = (s.rotation, s.scale, s.anim.frame());
						s.rotation = s.spin.turn(s.rotation, now);
						if let Some(scale) = s.anim.step_on(&m.sprites, &s.brush, now_ms) {
							s.scale = f64::from(scale);
						}
						// Turned or stepped (on virtual time: nothing while it stands).
						if (s.rotation, s.scale, s.anim.frame()) != before {
							crate::native::world_scene_changes::note();
						}
					}
					moves |= s.moves_in(rec);
				});
			}
			moves
		});
	}

	/// The live entities' sprites that may change on their own though their entity
	/// isn't noted as moving (see `moving_sprites`): a pass would miss them. Tests.
	pub(crate) fn unnoted_moving(&self, vm: &SQVM) -> usize {
		let m = self.machine.borrow();
		let Some(class) = m.sprite_class.clone() else { return 0 };
		(0..m.entities.len())
			.filter(|&i| m.entities[i].alive && !m.moving.has(m.owner(i)))
			.map(|i| &m.entities[i])
			.flat_map(|rec| rec.sprites.iter().map(move |(_, h)| (rec, h)))
			.filter(|(rec, h)| class.with_payload(vm, h, |s| s.moves_in(rec)).unwrap_or(false))
			.count()
	}

	/// What entity `id`'s portrait draws (`None` for no such live entity).
	pub(crate) fn portrait(&self, vm: &SQVM, id: i64) -> Option<crate::scene::ScenePortrait> {
		let m = self.machine.borrow();
		let class = m.sprite_class.clone()?;
		let rec = m.entities.iter().find(|rec| rec.alive && rec.id == id)?;
		let sprites = rec
			.sprites
			.iter()
			.filter_map(|(name, handle)| {
				class.with_payload(vm, handle, |s| crate::scene::PortraitSprite {
					name: name.to_string(),
					brush: s.brush.to_string(),
					color: s.color.color,
					scale: s.scale as f32,
					rotation: s.rotation,
					saturation: 1.0,
					flipped: s.flipped,
					offset: (s.offset.0 as f32, s.offset.1 as f32),
					visible: s.visible,
					in_portrait: s.in_portrait,
					keeps_screen_size: !s.scaling,
				})
			})
			.collect();
		Some(crate::scene::ScenePortrait {
			kind: crate::scene::PortraitKind::World,
			sprites,
			apply_offsets: rec.portrait_offsets,
		})
	}

	pub(crate) fn scene_entities(&self, vm: &SQVM) -> Vec<crate::scene::SceneEntity> {
		let now = real_time(vm);
		let m = self.machine.borrow();
		let (Some(class), Some(label_class)) = (m.sprite_class.clone(), m.label_class.clone()) else {
			return Vec::new();
		};
		// By id: a new entity may take a dead one's slot.
		let mut live: Vec<&EntityRecord> = m.entities.iter().filter(|rec| rec.alive).collect();
		live.sort_by_key(|rec| rec.id);
		live.into_iter()
			.map(|rec| crate::scene::SceneEntity {
				id: rec.id,
				pos: rec.pos,
				in_details: rec.in_details,
				key: rec.key + rec.z_offset,
				// Not made invisible (`setVisible(false)`: nothing of it is drawn, in sight
				// or not, as the company while it escorts a caravan), and in sight, or
				// still fading out of it (see `render`): a shown sprite's fade (a hidden
				// one's never finishes, as it isn't drawn).
				shown: rec.visible
					&& (rec.render.shown()
						|| rec.sprites.iter().any(|(_, h)| {
							class.with_payload(vm, h, |s| s.visible && !s.color.is_fading_done()).unwrap_or(false)
						})),
				sprites: rec
					.sprites
					.iter()
					.filter_map(|(name, handle)| {
						class.with_payload(vm, handle, |s| crate::scene::SceneSprite {
							name: name.clone(),
							brush: s.brush.clone(),
							color: s.color.shown(now),
							scale: s.scale,
							visible: s.visible,
							offset: s.offset,
							flipped: s.flipped,
							rotation: s.rotation,
							ignore_ambient: s.ignore_ambient,
							scaling: s.scaling,
							colorization: s.colorization,
							frame: s.anim.frame(),
						})
					})
					.collect(),
				labels: rec
					.labels
					.iter()
					.filter_map(|(name, handle)| {
						label_class.with_payload(vm, handle, |l| crate::scene::SceneLabel {
							name: name.clone(),
							key: rec.key + l.key_offset,
							text: l.text.clone(),
							// Labels don't fade: they show while the entity is in sight (and
							// not made invisible).
							visible: l.visible && rec.visible && rec.render.shown(),
							color: l.color,
							offset: l.offset,
						})
					})
					.collect(),
			})
			.collect()
	}

	/// Release every retained ref (instances, their sprites/labels, the stub classes,
	/// the method closures). Call before the VM is closed.
	pub fn clear(&self) {
		let mut m = self.machine.borrow_mut();
		m.entities.clear();
		m.by_identity.clear();
		m.by_id.clear();
		m.dead.clear();
		m.thinkers = think::Thinkers::default();
		m.natives = Rc::default();
		m.sprite_class = None;
		m.label_class = None;
		m.moving.clear();
		m.world = None;
	}
}
