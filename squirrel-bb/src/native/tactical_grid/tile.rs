//! The `TacticalTile` script class: one battle tile's fields and methods.

use squirrel::{ClassBuilder, FromArg, Native, SQVM, SqArray, SqClass, SqObjectType, SqStrongRef, SqTable, StackArgs, This};

use super::{Grid, TacticalGridState, TacticalTileData, detail, hex_distance, hex_distance_to, picking, tile_handle, vec};
use crate::native::map_epoch::MapEpoch;
use crate::native::overload::{Overload, overload_key, with_dispatcher};
use crate::native::vec::Position;
use crate::native::sprite_class::SpriteState;
use crate::native::world_query;

/// A script handle to one tile (a shared map + the tile's index), of the map that was
/// live when it was made (see `map_epoch`): its index is only read through the checks
/// below, which refuse a handle whose map has been cleared, resized or loaded since.
#[derive(Clone)]
pub(crate) struct TileHandle {
	pub(crate) grid: Grid,
	id: usize,
	epoch: MapEpoch,
}

impl TileHandle {
	/// A handle to tile `id` of the map `g` (`grid`, borrowed) is now.
	pub(crate) fn new(grid: &Grid, g: &TacticalGridState, id: usize) -> Self {
		TileHandle { grid: grid.clone(), id, epoch: g.epoch }
	}
	/// [`new`](Self::new) with the map not borrowed.
	pub(crate) fn live(grid: &Grid, id: usize) -> Self {
		let epoch = grid.borrow().epoch;
		TileHandle { grid: grid.clone(), id, epoch }
	}
	/// The tile's index in `g` (the map, borrowed), or the error `native` raises if the
	/// handle is of a map that no longer exists.
	#[inline]
	pub(crate) fn id_in(&self, g: &TacticalGridState, native: &str) -> Result<usize, String> {
		self.epoch.check(g.epoch, native, "tile")?;
		Ok(self.id)
	}
	/// [`id_in`](Self::id_in) with the map not borrowed.
	pub(crate) fn id(&self, native: &str) -> Result<usize, String> {
		self.id_in(&self.grid.borrow(), native)
	}
	fn with<R>(&self, native: &str, f: impl FnOnce(&TacticalTileData) -> R) -> Result<R, String> {
		let g = self.grid.borrow();
		Ok(f(&g.tiles[self.id_in(&g, native)?]))
	}
	fn with_mut<R>(&self, native: &str, f: impl FnOnce(&mut TacticalTileData) -> R) -> Result<R, String> {
		let mut g = self.grid.borrow_mut();
		let id = self.id_in(&g, native)?;
		Ok(f(&mut g.tiles[id]))
	}
	/// `f(map, index)` with the map borrowed, if the handle is of it.
	fn with_grid<R>(&self, native: &str, f: impl FnOnce(&TacticalGridState, usize) -> R) -> Result<R, String> {
		let g = self.grid.borrow();
		let id = self.id_in(&g, native)?;
		Ok(f(&g, id))
	}
	/// [`with_grid`](Self::with_grid), mutably.
	fn with_grid_mut<R>(&self, native: &str, f: impl FnOnce(&mut TacticalGridState, usize) -> R) -> Result<R, String> {
		let mut g = self.grid.borrow_mut();
		let id = self.id_in(&g, native)?;
		Ok(f(&mut g, id))
	}
	fn pos(&self, native: &str) -> Result<(f64, f64), String> {
		self.with(native, TacticalTileData::world_pos)
	}
}

/// The name of a `TacticalTile` member, for its errors.
macro_rules! member {
	($name:expr) => {
		concat!("TacticalTile.", $name)
	};
}

/// The methods every tile's `Properties` object delegates to: a small flag store
/// (`set`/`add`/`get`/`has`/`remove`), next to the plain `Effect` and
/// `IsMarkedForImpact` fields scripts read and write directly.
///
/// The tile's `IsCorpseSpawned` is whether its `Properties` hold a `Corpse` (probed: set
/// by `set("Corpse", …)` or `add("Corpse")`, even to null; cleared by `remove`; untouched
/// by `tile.clear()`), so those calls report the `Corpse` key to the map through
/// `set_corpse(tile, on)`.
pub(super) fn properties_delegate(vm: &mut SQVM, grid: &Grid) -> SqStrongRef {
	let src = r#"
	return {
		set = function( _key, _value ) { this.Flags[_key] <- _value; if (_key == "Corpse") this.__setCorpse(this.__tile, this.__epoch, true); },
		add = function( _key ) { this.Flags[_key] <- true; if (_key == "Corpse") this.__setCorpse(this.__tile, this.__epoch, true); },
		get = function( _key ) { return _key in this.Flags ? this.Flags[_key] : null; },
		has = function( _key ) { return _key in this.Flags; },
		remove = function( _key ) { if (_key in this.Flags) delete this.Flags[_key]; if (_key == "Corpse") this.__setCorpse(this.__tile, this.__epoch, false); }
	};
	"#;
	let set_corpse = {
		let g = grid.clone();
		// The `Properties` of a tile of a map that no longer exists change nothing.
		vm.make_closure(move |id: i64, epoch: i64, on: bool| {
			let mut g = g.borrow_mut();
			if i64::from(g.epoch.get()) != epoch {
				return;
			}
			if let Some(t) = usize::try_from(id).ok().and_then(|i| g.tiles.get_mut(i)) {
				t.is_corpse_spawned = on;
			}
		})
	};
	let f = vm.compile(src, "tile_properties").expect("tile properties delegate compiles");
	let delegate = f.call_ret::<SqStrongRef, _>(vm, ()).ok().flatten().expect("tile properties delegate builds");
	if let Some(mut d) = delegate.as_table(vm) {
		d.set("__setCorpse", set_corpse);
	}
	delegate
}

/// `tile.Properties`, made on first use.
pub(super) fn properties(t: &TileHandle, vm: &SQVM) -> Result<SqStrongRef, String> {
	const NAME: &str = member!("Properties");
	if let Some(p) = t.with(NAME, |d| d.properties.clone())? {
		return Ok(p);
	}
	let delegate = t.grid.borrow().properties_delegate.clone();
	let mut table = SqTable::new(vm);
	table.set("Effect", Option::<SqStrongRef>::None);
	table.set("IsMarkedForImpact", false);
	table.set("Flags", SqTable::new(vm).to_strong());
	table.set("__tile", t.id as i64);
	table.set("__epoch", i64::from(t.epoch.get()));
	if let Some(d) = delegate.and_then(|d| d.as_table(vm)) {
		table.set_delegate(&d);
	}
	let p = table.to_strong();
	t.with_mut(NAME, |d| d.properties = Some(p.clone()))?;
	Ok(p)
}

/// `tile.Items`, made on first use.
fn items(t: &TileHandle, vm: &SQVM) -> Result<SqStrongRef, String> {
	const NAME: &str = member!("Items");
	if let Some(i) = t.with(NAME, |d| d.items.clone())? {
		return Ok(i);
	}
	let a = SqArray::new(vm).to_strong();
	t.with_mut(NAME, |d| d.items = Some(a.clone()))?;
	Ok(a)
}

/// The set of a script array of faction ids.
fn factions(list: &SqArray) -> super::zone::FactionSet {
	super::zone::faction_mask(&list.to_vec::<i64>())
}

macro_rules! rw {
	($b:expr, $name:literal, $field:ident, $ty:ty) => {
		$b.property_try(
			$name,
			|t: &TileHandle| t.with(member!($name), |d| d.$field),
			|t: &mut TileHandle, v: $ty| t.with_mut(member!($name), |d| d.$field = v),
		)
	};
}

/// A read-only field, `$get` reading it from the tile's data.
macro_rules! ro {
	($b:expr, $name:literal, $get:expr, $ty:ty) => {
		$b.property_ro_try::<$ty>($name, |t: &TileHandle| t.with(member!($name), $get))
	};
}

/// `setColor(r, g, b)` with 0–1 channels (`0x4da490`): the tile's tint.
fn set_color_rgb(t: &mut TileHandle, r: f64, g: f64, b: f64) -> Result<(), String> {
	let byte = |v: f64| (((v as f32) * 255.0) as i32 as u32) & 0xff;
	t.with_mut(member!("setColor"), |d| d.color = 0xff00_0000 | byte(r) << 16 | byte(g) << 8 | byte(b))
}

/// `setColor("#rrggbb")` (`0x4da500`): the tile's tint; an unreadable colour changes
/// nothing.
fn set_color_text(t: &mut TileHandle, text: &str) -> Result<(), String> {
	let color = crate::native::color::parse_color(text);
	t.with_mut(member!("setColor"), |d| {
		if let Some(color) = color {
			d.color = color;
		}
	})
}

/// Clear tile `t` of what carries any of `flags` (everything for `None`): its details,
/// and through the clear hook the battle effects lying there (pools, landed heads).
pub(super) fn clear_tile(t: &TileHandle, vm: &SQVM, flags: Option<i64>) -> Result<(), String> {
	t.with_mut(member!("clear"), |d| match flags {
		None => d.details.clear(),
		Some(f) => d.details.retain(|detail| detail.borrow().flags & f == 0),
	})?;
	let hook = t.grid.borrow().clear_hook.clone();
	if let Some(hook) = hook {
		hook(vm, t.id, flags);
	}
	Ok(())
}

/// The flags of the 4-argument `spawnDetail`: an integer, or a bool, which reads as no
/// flags. Vanilla's `actor.spawnBloodDecals` calls `spawnDetail(decal, rand(0, 1) == 0,
/// false, 0)`, a bool where the flags go (the original reads garbage there).
struct DetailFlags(i64);

impl FromArg for DetailFlags {
	const MASK: &'static str = "i|b";
	fn from_arg(vm: &SQVM, value: SqStrongRef) -> Result<Self, String> {
		let flags = if value.kind() == SqObjectType::Integer { value.get_value::<i64>(vm).unwrap_or(0) } else { 0 };
		Ok(DetailFlags(flags))
	}
}

/// The fade-in of the 4-argument `spawnDetail`: a bool, or an integer by whether it isn't
/// 0 (the same `spawnBloodDecals` call passes `0`).
struct FadeIn(bool);

impl FromArg for FadeIn {
	const MASK: &'static str = "b|i";
	fn from_arg(vm: &SQVM, value: SqStrongRef) -> Result<Self, String> {
		let on = match value.kind() {
			SqObjectType::Bool => value.get_value::<bool>(vm).unwrap_or(false),
			_ => value.get_value::<i64>(vm).is_some_and(|n| n != 0),
		};
		Ok(FadeIn(on))
	}
}

/// `spawnDetail(brush [, flags [, mirrored [, fadeIn [, offset]]]])`: see `detail`;
/// `mirrored` is `None` when not given (the detail picks).
fn spawn_detail(
	t: &mut TileHandle,
	vm: &SQVM,
	brush: String,
	flags: i64,
	mirrored: Option<bool>,
	fade_in: bool,
	offset: (f32, f32),
) -> Result<Option<SqStrongRef>, String> {
	let spawn = detail::Spawn { brush, flags, mirrored, fade_in, offset };
	let now = crate::native::sprite_color::real_time(vm);
	let now_ms = crate::native::sprite_anim::virtual_ms(vm);
	let (class, sprites, rng, moving) = {
		let g = t.grid.borrow();
		t.id_in(&g, member!("spawnDetail"))?;
		let Some(class) = g.detail_class.clone() else { return Ok(None) };
		(class, g.sprites.clone(), g.engine_rng.clone(), g.moving.clone())
	};
	let Some(detail) = t.with_mut(member!("spawnDetail"), |d| detail::spawn(&mut d.details, spawn, &sprites, &rng, now, now_ms))? else {
		return Ok(None);
	};
	if detail.borrow().may_move() {
		moving.note(t.id);
	}
	Ok(Some(class.instantiate(vm, detail::DetailHandle(detail, t.id))))
}

pub(super) fn build_class(vm: &mut SQVM) -> SqClass<TileHandle> {
	let mut b = ClassBuilder::<TileHandle>::new("TacticalTile");
	b = rw!(b, "Level", level, i64);
	b = rw!(b, "Type", type_, i64);
	b = rw!(b, "Subtype", subtype, i64);
	b = rw!(b, "BlendPriority", blend_priority, i64);
	b = rw!(b, "IsBadTerrain", is_bad_terrain, bool);
	b = rw!(b, "IsSpecialTerrain", is_special_terrain, bool);
	b = rw!(b, "IsDefensibleTerrain", is_defensible_terrain, bool);
	b = rw!(b, "IsHidingEntity", is_hiding_entity, bool);
	// Read-only: it follows `Properties` (see `properties_delegate`).
	b = ro!(b, "IsCorpseSpawned", |d: &TacticalTileData| d.is_corpse_spawned, bool);
	b = ro!(b, "IsDiscovered", |d: &TacticalTileData| d.is_discovered, bool);
	b = rw!(b, "IsContainingItemsFlipped", is_containing_items_flipped, bool);
	b = b.property_ro_try("ID", |t: &TileHandle| t.id(member!("ID")).map(|id| id as i64));
	// The axial coords (`Coords.X`/`Coords.Y`) as plain fields.
	b = ro!(b, "X", |d: &TacticalTileData| d.q, i64);
	b = ro!(b, "Y", |d: &TacticalTileData| d.r, i64);
	b = ro!(b, "TVHeight", |d: &TacticalTileData| d.tv_height, i64);
	b = ro!(b, "TVTerrain", |d: &TacticalTileData| d.tv_terrain, i64);
	b = ro!(b, "TVLevelDisadvantage", |d: &TacticalTileData| d.tv_level_disadvantage, i64);
	b = ro!(b, "TVTotal", |d: &TacticalTileData| d.tv_total, i64);
	b = ro!(b, "IsVisibleForPlayer", |d: &TacticalTileData| d.vis_mask.contains(1), bool);
	b = b.property_ro_try("IsVisibleForEntity", |t: &TileHandle| {
		t.with_grid(member!("IsVisibleForEntity"), |g, id| g.tiles[id].vis_stamp == g.vis_stamp)
	});
	b = ro!(b, "IsEmpty", |d: &TacticalTileData| d.occupant.is_none(), bool);
	b = ro!(b, "IsOccupiedByActor", |d: &TacticalTileData| d.occupant.as_ref().is_some_and(|o| o.1), bool);
	b = b
		.property_obj_try("Coords", |t, vm| {
			let (q, r) = t.with(member!("Coords"), |d| (d.q, d.r))?;
			Ok(super::coords(&t.grid, vm, q, r))
		})
		.property_obj_try("SquareCoords", |t, vm| {
			let (c, r) = t.with(member!("SquareCoords"), |d| (d.col, d.row))?;
			Ok(super::coords(&t.grid, vm, c, r))
		})
		.property_obj_try("Pos", |t, vm| Ok(vec(vm, t.pos(member!("Pos"))?).ok().flatten().unwrap_or_else(|| xy(vm, 0, 0))))
		.property_obj_try("Properties", properties)
		.property_obj_try("Items", items);
	// Set by the item scripts as items are dropped and picked up.
	b = rw!(b, "IsContainingItems", is_containing_items, bool);

	b = b
.method("hasLineOfSightTo", |t: &mut TileHandle, target: Native<TileHandle>, range: i64| -> Result<bool, String> {
			const NAME: &str = member!("hasLineOfSightTo");
			let lookup = t.grid.borrow().occupant_lookup.clone();
			let occupants = lookup.map_or_else(|| vec![None; t.grid.borrow().tiles.len()], |f| f());
			let mut g = t.grid.borrow_mut();
			let (from, to) = (t.id_in(&g, NAME)?, target.0.id_in(&g, NAME)?);
			Ok(g.line_of_sight(&occupants, from, to, range))
		})
		.method("addVisibilityForFaction", |t: &mut TileHandle, f: i64| {
			t.with_grid_mut(member!("addVisibilityForFaction"), |g, id| g.add_visibility(id, f))
		})
		.method("addVisibilityForCurrentEntity", |t: &mut TileHandle| {
			t.with_grid_mut(member!("addVisibilityForCurrentEntity"), |g, id| {
				let stamp = g.vis_stamp;
				g.tiles[id].vis_stamp = stamp;
			})
		})
		.method("getEntity", |t: &mut TileHandle| -> Result<Option<SqStrongRef>, String> {
			t.with(member!("getEntity"), |d| d.occupant.as_ref().map(|o| o.0.clone()))
		})
		.method("spawnObject", |t: &mut TileHandle, vm: &SQVM, path: String| -> Result<SqStrongRef, String> {
			let id = t.id(member!("spawnObject"))?;
			let spawner = t.grid.borrow().object_spawner.clone().ok_or("spawnObject: no entity host")?;
			spawner(vm, &path, id)
		})
		// Whatever stands here leaves the map and the battle (the entity host's
		// `remove_object`); a map without one only frees the tile.
		.method("removeObject", |t: &mut TileHandle, vm: &SQVM| -> Result<(), String> {
			let id = t.id(member!("removeObject"))?;
			let remover = t.grid.borrow().object_remover.clone();
			match remover {
				Some(remove) => remove(vm, id),
				None => t.with_mut(member!("removeObject"), |d| d.occupant = None),
			}
		})
		.method("setBrush", |t: &mut TileHandle, brush: String| t.with_mut(member!("setBrush"), |d| d.brush = brush))
		// setColor, clear and spawnDetail are Sqrat overloads (`__sqrat_ol_ <name>_<N>`
		// leaves under a strict dispatcher, see `overload`).
		.method(&overload_key("setColor", 1), |t: &mut TileHandle, text: &str| set_color_text(t, text))
		.method(&overload_key("setColor", 3), set_color_rgb)
		.method(&overload_key("clear", 0), |t: &mut TileHandle, vm: &SQVM| clear_tile(t, vm, None))
		.method(&overload_key("clear", 1), |t: &mut TileHandle, vm: &SQVM, flags: i64| clear_tile(t, vm, Some(flags)))
		.method(&overload_key("spawnDetail", 1), |t: &mut TileHandle, vm: &SQVM, brush: String| {
			spawn_detail(t, vm, brush, 0, None, false, (0.0, 0.0))
		})
		.method(&overload_key("spawnDetail", 2), |t: &mut TileHandle, vm: &SQVM, brush: String, flags: i64| {
			spawn_detail(t, vm, brush, flags, None, false, (0.0, 0.0))
		})
		.method(&overload_key("spawnDetail", 3), |t: &mut TileHandle, vm: &SQVM, brush: String, flags: i64, mirrored: bool| {
			spawn_detail(t, vm, brush, flags, Some(mirrored), false, (0.0, 0.0))
		})
		.method(
			&overload_key("spawnDetail", 4),
			|t: &mut TileHandle, vm: &SQVM, brush: String, flags: DetailFlags, mirrored: bool, fade_in: FadeIn| {
				spawn_detail(t, vm, brush, flags.0, Some(mirrored), fade_in.0, (0.0, 0.0))
			},
		)
		.method(
			&overload_key("spawnDetail", 5),
			|t: &mut TileHandle, vm: &SQVM, brush: String, flags: i64, mirrored: bool, fade_in: bool, offset: Position| {
				spawn_detail(t, vm, brush, flags, Some(mirrored), fade_in, offset.f32())
			},
		);
	for name in ["setColor", "clear", "spawnDetail"] {
		b = with_dispatcher(b, name);
	}
	b = b
		.method("hasNextTile", |t: &mut TileHandle, dir: i64| -> Result<bool, String> {
			t.with_grid(member!("hasNextTile"), |g, id| g.neighbour(id, dir).is_some())
		})
		.method("getNextTile", |t: &mut TileHandle, vm: &SQVM, dir: i64| -> Result<SqStrongRef, String> {
			let id = t.with_grid(member!("getNextTile"), |g, id| g.neighbour(id, dir))?.ok_or("getNextTile: no tile in that direction")?;
			tile_handle(&t.grid, vm, id).ok_or_else(|| "getNextTile: no tile class".to_string())
		})
		.method("isSameTileAs", |t: &mut TileHandle, other: Native<TileHandle>| -> Result<bool, String> {
			const NAME: &str = member!("isSameTileAs");
			let g = t.grid.borrow();
			Ok(t.id_in(&g, NAME)? == other.0.id_in(&g, NAME)?)
		})
		.method("getPosBetweenThisAnd", |t: &mut TileHandle, vm: &SQVM, other: Native<TileHandle>| -> Result<Option<SqStrongRef>, String> {
			const NAME: &str = member!("getPosBetweenThisAnd");
			let (x, y) = {
				let g = t.grid.borrow();
				picking::midpoint(&g, t.id_in(&g, NAME)?, other.0.id_in(&g, NAME)?)
			};
			vec(vm, (x as f64, y as f64))
		})
		.method("getTileBetweenThisAnd", |t: &mut TileHandle, vm: &SQVM, other: Native<TileHandle>| -> Result<SqStrongRef, String> {
			const NAME: &str = member!("getTileBetweenThisAnd");
			let (from, to) = {
				let g = t.grid.borrow();
				(t.id_in(&g, NAME)?, other.0.id_in(&g, NAME)?)
			};
			let id = if from == to {
				from
			} else {
				let mut g = t.grid.borrow_mut();
				let masks = g.hex_masks().ok_or("getTileBetweenThisAnd: the game data has no gfx/masks/hex_mask.0-3")?;
				let level = g.camera.level;
				picking::tile_between(&g, &masks, level, from, to)
			};
			tile_handle(&t.grid, vm, id).ok_or_else(|| "getTileBetweenThisAnd: no tile class".to_string())
		})
		// getDistanceTo(tile) or (x, y) in axial coords: Sqrat overloads.
		.method(&overload_key("getDistanceTo", 1), |t: &mut TileHandle, other: Native<TileHandle>| -> Result<i64, String> {
			const NAME: &str = member!("getDistanceTo");
			let g = t.grid.borrow();
			Ok(hex_distance(&g.tiles[t.id_in(&g, NAME)?], &g.tiles[other.0.id_in(&g, NAME)?]))
		})
		.method(&overload_key("getDistanceTo", 2), |t: &mut TileHandle, x: i64, y: i64| -> Result<i64, String> {
			t.with(member!("getDistanceTo"), |d| hex_distance_to(d, x, y))
		})
		.native_method("getDistanceTo", {
			let overload = Overload::new("getDistanceTo");
			move |vm: &SQVM, this: This, args: StackArgs| overload.dispatch(vm, this, args)
		})
		.method("getDirectionTo", |t: &mut TileHandle, other: Native<TileHandle>| -> Result<i64, String> {
			const NAME: &str = member!("getDirectionTo");
			let g = t.grid.borrow();
			Ok(super::direction_between(&g, t.id_in(&g, NAME)?, other.0.id_in(&g, NAME)?) as i64)
		})
		.method("getDirection8To", |t: &mut TileHandle, other: Native<TileHandle>| -> Result<i64, String> {
			const NAME: &str = member!("getDirection8To");
			Ok(world_query::direction8(t.pos(NAME)?, other.0.pos(NAME)?))
		})
		// Zones of control and of occupation (see `zone`): adding/removing applies to the
		// neighbours; the counts and checks read this tile.
		.method("addZoneOfControl", |t: &mut TileHandle, f: i64| {
			t.with_grid_mut(member!("addZoneOfControl"), |g, id| g.apply_zone(id, f, false, true))
		})
		.method("removeZoneOfControl", |t: &mut TileHandle, f: i64| {
			t.with_grid_mut(member!("removeZoneOfControl"), |g, id| g.apply_zone(id, f, false, false))
		})
		.method("getZoneOfControlCount", |t: &mut TileHandle, f: i64| -> Result<i64, String> {
			t.with(member!("getZoneOfControlCount"), |d| d.zoc.count(f))
		})
		.method("getZoneOfControlCountOtherThan", |t: &mut TileHandle, allied: SqArray| -> Result<i64, String> {
			let mask = factions(&allied);
			t.with(member!("getZoneOfControlCountOtherThan"), |d| d.zoc.count_outside(&mask))
		})
		.method("hasZoneOfControlOtherThan", |t: &mut TileHandle, allied: SqArray| -> Result<bool, String> {
			let mask = factions(&allied);
			t.with(member!("hasZoneOfControlOtherThan"), |d| d.zoc.has_outside(&mask))
		})
		.method("addZoneOfOccupation", |t: &mut TileHandle, f: i64| {
			t.with_grid_mut(member!("addZoneOfOccupation"), |g, id| g.apply_zone(id, f, true, true))
		})
		.method("removeZoneOfOccupation", |t: &mut TileHandle, f: i64| {
			t.with_grid_mut(member!("removeZoneOfOccupation"), |g, id| g.apply_zone(id, f, true, false))
		})
		.method("getZoneOfOccupationCount", |t: &mut TileHandle, f: i64| -> Result<i64, String> {
			t.with(member!("getZoneOfOccupationCount"), |d| d.zoo.count(f))
		})
		.method("getZoneOfOccupationCountOtherThan", |t: &mut TileHandle, allied: SqArray| -> Result<i64, String> {
			let mask = factions(&allied);
			t.with(member!("getZoneOfOccupationCountOtherThan"), |d| d.zoo.count_outside(&mask))
		})
		.method("hasZoneOfOccupationOtherThan", |t: &mut TileHandle, allied: SqArray| -> Result<bool, String> {
			let mask = factions(&allied);
			t.with(member!("hasZoneOfOccupationOtherThan"), |d| d.zoo.has_outside(&mask))
		});
	b.build(vm)
}

fn xy(vm: &SQVM, x: i64, y: i64) -> SqStrongRef {
	let mut t = SqTable::new(vm);
	t.set("X", x);
	t.set("Y", y);
	t.to_strong()
}
