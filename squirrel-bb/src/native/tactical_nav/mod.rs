//! The tactical navigator (`Tactical.getNavigator()`): path search over the battle map
//! ([`pathfind`]), what a path costs a unit ([`cost`]), and the shared search settings
//! ([`settings`]). All reproduced from the original's natives.
//!
//! The current path lives here: `findPath` replaces it, `clipPathToDistance`,
//! `popLastWaypoint` and `clearPath` trim it, and the cost queries read it. Units move
//! along it with `travel` ([`travel`]) or straight to a tile with `teleport`
//! ([`teleport`]), and swap places with `switchEntities`.
//!
//! The path, the move and the teleports are the battle's: `Tactical.clearScene()` ends
//! them with the map they are on ([`end_battle`]). A move or teleport is also its unit's:
//! it ends when the unit dies or a script takes it off the map ([`unit_left`]). Either
//! way it ends where it is: nothing lands, no callback runs.
//!
//! Host-owned like the other services: it holds script references, so
//! [`clear`](TacticalNavigator::clear) it before the VM closes.

mod cost;
#[cfg(test)]
mod ground_truth;
pub(crate) mod heap;
mod hop;
pub use hop::BattleMotion;
mod pathfind;
mod settings;
mod teleport;
mod travel;
mod visual;

use std::cell::RefCell;
use std::rc::Rc;

use squirrel::{ClassBuilder, Native, Number, Retained, SQVM, SqClass, SqStrongRef, SqTable, StackArgs, This, Truncating, Variadic};

use crate::native::TacticalGrid;
use crate::native::map_epoch::MapEpoch;
use crate::native::overload::{Overload, overload_key};
use crate::native::entity_arg::Actor;
use crate::native::tactical_entities::Units;
use crate::native::tactical_grid::{self, Grid, TileHandle};
use pathfind::{Query, Step};
use settings::{NavSettings, SettingsHandle};
use teleport::TeleportArgs;

struct NavState {
	grid: Grid,
	units: Units,
	/// The move in progress (`travel`), if any.
	travel: Option<travel::Travel>,
	/// Teleports in progress, in the order they started.
	teleports: Vec<teleport::Teleport>,
	settings: Rc<RefCell<NavSettings>>,
	path: Vec<Step>,
	/// The map the path and its footsteps were made on (see `map_epoch`): on another,
	/// they are dropped before use.
	path_epoch: MapEpoch,
	settings_class: Option<SqClass<SettingsHandle>>,
	/// The one `Tactical.getNavigator()` instance.
	instance: Option<SqStrongRef>,
	/// How moves are paced (the host's choice).
	motion: BattleMotion,
	/// The path's footsteps (`buildVisualisation`).
	markers: Vec<visual::Marker>,
	/// [`occupants_into`](Self::occupants_into)'s buffer for `findPath`, kept between
	/// searches.
	occupant_buf: Vec<Option<i64>>,
}

impl NavState {
	fn settings_handle(&self, vm: &SQVM) -> Option<SqStrongRef> {
		let class = self.settings_class.clone()?;
		Some(class.instantiate(vm, SettingsHandle(self.settings.clone())))
	}

	/// The faction of whoever stands on each tile.
	fn occupants(&self) -> Vec<Option<i64>> {
		let mut out = Vec::new();
		self.occupants_into(&mut out);
		out
	}

	/// [`occupants`](Self::occupants) into `out` (cleared first).
	fn occupants_into(&self, out: &mut Vec<Option<i64>>) {
		let g = self.grid.borrow();
		out.clear();
		out.extend(g.tiles.iter().map(|t| {
			t.occupant
				.as_ref()
				.map(|(e, _)| self.units.info(e.identity()).map_or(0, |u| u.faction))
		}));
	}

	/// Drop the path and its footsteps if the map they were made on no longer exists
	/// (cleared, resized or loaded since): their tile indices belong to it.
	fn forget_stale_path(&mut self) {
		let live = self.grid.borrow().epoch;
		if self.path_epoch != live {
			self.path.clear();
			self.markers.clear();
			self.path_epoch = live;
		}
	}

	/// The tile a placed unit stands on.
	fn unit_tile(&self, entity: &Actor) -> Option<usize> {
		self.units.info(entity.identity)?.tile
	}
}

/// A script handle to the navigator.
#[derive(Clone)]
struct NavHandle(Rc<RefCell<NavState>>);

pub struct TacticalNavigator {
	state: Rc<RefCell<NavState>>,
}

impl TacticalNavigator {
	pub(crate) fn new(grid: &TacticalGrid, units: Units) -> Self {
		TacticalNavigator {
			state: Rc::new(RefCell::new(NavState {
				grid: grid.handle(),
				units,
				travel: None,
				settings: Rc::new(RefCell::new(NavSettings::default())),
				path: Vec::new(),
				path_epoch: MapEpoch::default(),
				settings_class: None,
				instance: None,
				teleports: Vec::new(),
				motion: BattleMotion::default(),
				markers: Vec::new(),
				occupant_buf: Vec::new(),
			})),
		}
	}

	/// The path's footsteps as drawn now.
	pub(crate) fn scene_path(&self) -> Vec<crate::scene::tactical::ScenePathStep> {
		self.state.borrow_mut().forget_stale_path();
		visual::scene(&self.state.borrow())
	}

	/// How units' moves are paced (see [`BattleMotion`]).
	pub fn set_motion(&self, motion: BattleMotion) {
		self.state.borrow_mut().motion = motion;
	}

	/// Build the navigator and settings classes, set `Tactical.getNavigator` and
	/// `Tactical.update`, and end the battle's moves in `Tactical.clearScene()`. Call
	/// once, after the battle map is installed (its `clearScene` is wrapped).
	pub fn install(&self, vm: &mut SQVM) {
		let grid = self.state.borrow().grid.clone();
		let settings_class = settings::build_class(vm, grid);
		self.state.borrow_mut().settings_class = Some(settings_class);
		let class = build_class(vm);
		let instance = class.instantiate(vm, NavHandle(self.state.clone()));
		self.state.borrow_mut().instance = Some(instance.clone());
		let get = vm.make_closure(move || instance.clone());
		// Tactical.update(): the original updates the navigator (teleports in flight), the
		// camera shaker and the weather; only the first is logic.
		let update = {
			let st = self.state.clone();
			vm.make_closure(move |vm: &SQVM| -> Result<(), String> { teleport::update(&st, vm) })
		};
		let inner_clear = SqTable::root(vm).get::<SqTable>("Tactical").and_then(|t| t.get::<SqStrongRef>("clearScene"));
		let clear_scene = {
			let st = self.state.clone();
			vm.make_closure(move |vm: &SQVM| -> Result<(), String> {
				end_battle(&st, vm);
				match &inner_clear {
					Some(inner) => inner.call(vm, ()),
					None => Ok(()),
				}
			})
		};
		// The entity host holds this for as long as it lives: no strong reference back.
		let st = Rc::downgrade(&self.state);
		self.state.borrow().units.on_leave(move |vm, identity| {
			if let Some(st) = st.upgrade() {
				unit_left(&st, vm, identity);
			}
		});
		let mut tactical = SqTable::root(vm)
			.get::<SqTable>("Tactical")
			.expect("Tactical table must be installed before TacticalNavigator");
		tactical.set("getNavigator", get);
		tactical.set("update", update);
		tactical.set("clearScene", clear_scene);
	}

	/// Release every script reference. Call before the VM is closed.
	pub fn clear(&self) {
		let mut st = self.state.borrow_mut();
		st.instance = None;
		st.settings_class = None;
		st.path.clear();
		st.travel = None;
		st.teleports.clear();
	}
}

/// `Tactical.clearScene()`'s share: the battle's move, teleports, path and footsteps end
/// with its map, and the settings let go of its tiles. The scripts gate on
/// `IsTravelling`, so a move left behind would hold up every battle after it.
fn end_battle(nav: &Rc<RefCell<NavState>>, vm: &SQVM) {
	let (units, travel, teleports) = {
		let mut st = nav.borrow_mut();
		st.path.clear();
		st.markers.clear();
		{
			let mut settings = st.settings.borrow_mut();
			settings.consider_empty = None;
			settings.avoid_tile = None;
		}
		(st.units.clone(), st.travel.take(), std::mem::take(&mut st.teleports))
	};
	if let Some(t) = travel {
		t.abandon(&units, vm);
	}
	for t in teleports {
		t.abandon(&units, vm);
	}
}

/// The unit with this identity left the battle (see `Units::on_leave`): its move (with
/// the path it was on) or its teleport ends with it. A switch's other unit flies on.
fn unit_left(nav: &Rc<RefCell<NavState>>, vm: &SQVM, identity: i64) {
	let (units, travel, teleports) = {
		let mut st = nav.borrow_mut();
		let units = st.units.clone();
		let travel = st.travel.take_if(|t| units.same(t.identity, identity));
		if travel.is_some() {
			st.path.clear();
		}
		let (left, stay) = std::mem::take(&mut st.teleports).into_iter().partition(|t| units.same(t.identity, identity));
		st.teleports = stay;
		let left: Vec<teleport::Teleport> = left;
		(units, travel, left)
	};
	if let Some(t) = travel {
		t.abandon(&units, vm);
	}
	for t in teleports {
		t.abandon(&units, vm);
	}
}

/// `getCostForPath`'s result when there's no unit on the map or no path.
fn empty_cost(vm: &SQVM) -> SqStrongRef {
	let mut t = SqTable::new(vm);
	for k in ["ActionPoints", "Fatigue", "ActionPointsRequired", "FatigueRequired", "Tiles"] {
		t.set(k, 0i64);
	}
	for k in ["IsComplete", "IsTraversable", "IsMissingActionPoints", "IsMissingFatigue"] {
		t.set(k, false);
	}
	for k in ["First", "End", "LastBeforeEnd"] {
		t.set(k, 0i64);
	}
	t.to_strong()
}

fn cost_table(vm: &SQVM, grid: &Grid, c: &cost::PathCost) -> SqStrongRef {
	let tile = |id: usize| tactical_grid::tile_handle(grid, vm, id);
	let mut t = SqTable::new(vm);
	t.set("ActionPoints", c.ap as i64);
	t.set("Fatigue", c.fatigue as i64);
	t.set("ActionPointsRequired", c.ap_required as i64);
	t.set("FatigueRequired", c.fatigue_required as i64);
	t.set("Tiles", c.tiles as i64);
	t.set("IsComplete", c.is_complete);
	t.set("IsTraversable", false);
	t.set("IsMissingActionPoints", c.missing_ap);
	t.set("IsMissingFatigue", c.missing_fatigue);
	t.set("First", tile(c.first));
	t.set("End", tile(c.end));
	t.set("LastBeforeEnd", tile(c.last_before_end));
	t.set("SecondLastBeforeEnd", tile(c.second_last_before_end));
	t.to_strong()
}

fn build_class(vm: &mut SQVM) -> SqClass<NavHandle> {
	ClassBuilder::<NavHandle>::new("TacticalNavigator")
		// The current path's steps (probed: `findPath`, `clipPathToDistance`,
		// `popLastWaypoint` and `clearPath` all keep it current; 0 after a failed search).
		.property_ro("NumPathWaypoints", |n: &NavHandle| {
			let mut st = n.0.borrow_mut();
			st.forget_stale_path();
			st.path.len() as i64
		})
		.method("createSettings", |n: &mut NavHandle, vm: &SQVM| -> Option<SqStrongRef> {
			let st = n.0.borrow();
			*st.settings.borrow_mut() = NavSettings::default();
			st.settings_handle(vm)
		})
		.method("getLastSettings", |n: &mut NavHandle, vm: &SQVM| -> Option<SqStrongRef> { n.0.borrow().settings_handle(vm) })
		.method(
			"findPath",
			|n: &mut NavHandle, from: Native<TileHandle>, to: Native<TileHandle>, s: Native<SettingsHandle>, within: i64| -> Result<bool, String> {
				const NAME: &str = "TacticalNavigator.findPath";
				let mut st = n.0.borrow_mut();
				let (from, to, epoch) = {
					let g = st.grid.borrow();
					(from.0.id_in(&g, NAME)?, to.0.id_in(&g, NAME)?, g.epoch)
				};
				// The original refuses (keeping the path) while a unit is moving.
				if st.travel.is_some() {
					return Ok(false);
				}
				st.path.clear();
				st.path_epoch = epoch;
				let mut occupants = std::mem::take(&mut st.occupant_buf);
				st.occupants_into(&mut occupants);
				let settings = s.0.0.borrow().clone();
				let path = {
					let g = st.grid.borrow();
					let q = Query {
						grid: &g,
						occupant: &occupants,
						settings: &settings,
					};
					pathfind::find_path(&q, from, to, within as i32)
				};
				st.occupant_buf = occupants;
				match path {
					Some(p) => {
						st.path = p;
						Ok(true)
					}
					None => Ok(false),
				}
			},
		)
		.method("clearPath", |n: &mut NavHandle| n.0.borrow_mut().path.clear())
		.method("popLastWaypoint", |n: &mut NavHandle| {
			let mut st = n.0.borrow_mut();
			st.forget_stale_path();
			st.path.pop();
		})
		// Keep the leading steps within `d` of `tile`; cut from the first one beyond.
		.method("clipPathToDistance", |n: &mut NavHandle, tile: Native<TileHandle>, d: i64| -> Result<(), String> {
			let st = &mut *n.0.borrow_mut();
			st.forget_stale_path();
			let g = st.grid.borrow();
			pathfind::clip_to_distance(&g, &mut st.path, tile.0.id_in(&g, "TacticalNavigator.clipPathToDistance")?, d);
			Ok(())
		})
		.method(
			"getCostForPath",
			|n: &mut NavHandle, vm: &SQVM, entity: Actor, s: Native<SettingsHandle>, ap: i64, fatigue: Truncating| -> SqStrongRef {
				// Vanilla's AI passes a float fatigue budget, taken truncated.
				let fatigue = fatigue.0;
				n.0.borrow_mut().forget_stale_path();
				let st = n.0.borrow();
				let Some(from) = st.unit_tile(&entity) else { return empty_cost(vm) };
				if st.path.is_empty() {
					return empty_cost(vm);
				}
				let occupants = st.occupants();
				let settings = s.0.0.borrow().clone();
				let c = {
					let g = st.grid.borrow();
					cost::cost_for_path(&g, |i| occupants[i].is_some(), &st.path, &settings, from, ap as i32, fatigue as i32)
				};
				cost_table(vm, &st.grid, &c)
			},
		)
		// getTurnsRequiredForPath(unit, settings, ap) or (unit, settings, ap, target tile,
		// faction): Sqrat overloads.
		// Vanilla's AI passes a float AP budget, taken truncated.
		.method(
			&overload_key("getTurnsRequiredForPath", 3),
			|n: &mut NavHandle, entity: Actor, s: Native<SettingsHandle>, ap: Truncating| -> f64 {
				turns_required(n, &entity, &s.0, ap.0, None)
			},
		)
		.method(
			&overload_key("getTurnsRequiredForPath", 5),
			|n: &mut NavHandle, entity: Actor, s: Native<SettingsHandle>, ap: Truncating, tile: Native<TileHandle>, faction: i64| -> Result<f64, String> {
				let tile = tile.0.id("TacticalNavigator.getTurnsRequiredForPath")?;
				Ok(turns_required(n, &entity, &s.0, ap.0, Some((tile, faction))))
			},
		)
		.native_method("getTurnsRequiredForPath", {
			let overload = Overload::new("getTurnsRequiredForPath");
			move |vm: &SQVM, this: This, args: StackArgs| overload.dispatch(vm, this, args)
		})
		// isTravelling(entity): whether any unit is moving along a path (the original asks
		// that, whoever the entity), or that one is teleporting.
		.method("isTravelling", |n: &mut NavHandle, entity: Actor| -> bool {
			let st = n.0.borrow();
			st.travel.is_some() || st.teleports.iter().any(|t| t.identity == entity.identity)
		})
		.property_ro("HasValidPath", |n: &NavHandle| {
			let mut st = n.0.borrow_mut();
			st.forget_stale_path();
			!st.path.is_empty()
		})
		.property_ro("IsTravelling", |n: &NavHandle| {
			let st = n.0.borrow();
			st.travel.is_some() || !st.teleports.is_empty()
		})
		// travel(entity, ap, fatigue): start or continue moving along the path (see
		// `travel`); true while the move is under way.
		.method("travel", |n: &mut NavHandle, vm: &SQVM, entity: Actor, _ap: Number, _fatigue: Number| -> Result<bool, String> {
			travel::travel(&n.0, vm, &entity)
		})
		// teleport(entity, tile, onDone, tag, flag[, speed]) (see `teleport`): Sqrat overloads.
		.method(
			&overload_key("teleport", 5),
			|n: &mut NavHandle, vm: &SQVM, entity: Actor, dest: Native<TileHandle>, on_done: Option<SqStrongRef>, tag: Retained, fades: bool| {
				let dest = dest.0.id("TacticalNavigator.teleport")?;
				let args = TeleportArgs { entity, dest, on_done, tag: tag.0, fades, speed: 1.0 };
				teleport::teleport(&n.0, vm, args)
			},
		)
		.method(
			&overload_key("teleport", 6),
			|n: &mut NavHandle,
			 vm: &SQVM,
			 entity: Actor,
			 dest: Native<TileHandle>,
			 on_done: Option<SqStrongRef>,
			 tag: Retained,
			 fades: bool,
			 speed: Number| {
				let dest = dest.0.id("TacticalNavigator.teleport")?;
				let args = TeleportArgs { entity, dest, on_done, tag: tag.0, fades, speed: speed.0 as f32 };
				teleport::teleport(&n.0, vm, args)
			},
		)
		.native_method("teleport", {
			let overload = Overload::new("teleport");
			move |vm: &SQVM, this: This, args: StackArgs| overload.dispatch(vm, this, args)
		})
		// switchEntities(a, b, onDone, tag, speed) (see `teleport`).
		.method(
			"switchEntities",
			|n: &mut NavHandle, vm: &SQVM, a: Actor, b: Actor, on_done: Option<SqStrongRef>, tag: Retained, speed: Number| {
				teleport::switch_entities(&n.0, vm, (&a, &b), on_done, tag.0, speed.0)
			},
		)
		// The path overlay is visual.
		// buildVisualisation(entity, settings, ap, fatigue): the path's footsteps (see
		// `visual`); the costs are the navigator's own settings, not `settings`.
		.method(
			"buildVisualisation",
			|n: &mut NavHandle, entity: Actor, _settings: Native<SettingsHandle>, ap: Number, fatigue: Number| {
				let mut st = n.0.borrow_mut();
				st.forget_stale_path();
				st.markers.clear();
				if let Some(start) = st.unit_tile(&entity) {
					visual::build(&mut st, start, ap.0 as i64, fatigue.0 as i64);
				}
			},
		)
		.method("clearVisualisation", |n: &mut NavHandle| n.0.borrow_mut().markers.clear())
		.method("render", |_n: &mut NavHandle| {})
		.method("update", |_n: &mut NavHandle, _a: Variadic<Retained>| {})
		.build(vm)
}

/// `getTurnsRequiredForPath` with 3 or 5 arguments (see the overloads above); `target` is
/// the 5-argument form's tile and faction.
fn turns_required(n: &NavHandle, entity: &Actor, settings: &SettingsHandle, ap: i64, target: Option<(usize, i64)>) -> f64 {
	n.0.borrow_mut().forget_stale_path();
	let st = n.0.borrow();
	let settings = settings.0.borrow().clone();
	let Some(from) = st.unit_tile(entity) else { return 0.0 };
	if st.path.is_empty() {
		return 0.0;
	}
	let g = st.grid.borrow();
	cost::turns_required(&g, &st.path, &settings, from, ap as i32, target) as f64
}
