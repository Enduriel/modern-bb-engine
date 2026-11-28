//! [`ScriptObject`]: a native parameter that takes a script object of a given class: the
//! object's table, or a `WeakTableRef` to it (`scripts/tools/weak_table_ref.nut`, how
//! scripts such as the AI hold entities and skills). The original's natives resolve an
//! entity either way through its `CppInstance`, which a `WeakTableRef` forwards to the
//! table.
//!
//! The kind is a script class the table's class must be or derive from (as `isKindOf`
//! walks it): [`TacticalEntity`] (`scripts/entity/tactical/entity`), [`Actor`]
//! (`scripts/entity/tactical/actor`), [`WorldEntity`] (`scripts/entity/world/world_entity`),
//! [`Skill`] (`scripts/skills/skill`).
//! Anything else is an error: another value, an instance of another class than
//! `WeakTableRef` (or a mod's subclass of it), a `WeakTableRef` to something other than a
//! table, a table of another class. (The original took any of those as "no entity",
//! probed 2026-11-02.)
//!
//! A `WeakTableRef` whose table is gone is still "no entity", as in the original (probed:
//! `getDistanceTo` 0, `isVisibleToEntity` false): scripts keep references to entities
//! that die. Whether an entity of the right class is one the engine still has is the
//! native's business, also "no entity" when it isn't.

use std::marker::PhantomData;

use squirrel::{FromArg, SQVM, SqObjectType, SqStrongRef, SqTable};

use crate::hash::class_name_hash;

/// A kind of script object: the class a [`ScriptObject`] argument's class must derive
/// from.
pub(crate) trait ObjectKind: 'static {
	/// The class's script path.
	const CLASS: &'static str;
	/// What the error calls it ("an actor").
	const NAME: &'static str;
}

/// Any battle entity: a unit, an object (`scripts/entity/tactical/entity`).
pub(crate) struct Tactical;
impl ObjectKind for Tactical {
	const CLASS: &'static str = "scripts/entity/tactical/entity";
	const NAME: &'static str = "a tactical entity";
}

/// A battle unit (`scripts/entity/tactical/actor`).
pub(crate) struct ActorKind;
impl ObjectKind for ActorKind {
	const CLASS: &'static str = "scripts/entity/tactical/actor";
	const NAME: &'static str = "an actor";
}

/// A world map entity: a party, a location (`scripts/entity/world/world_entity`).
pub(crate) struct World;
impl ObjectKind for World {
	const CLASS: &'static str = "scripts/entity/world/world_entity";
	const NAME: &'static str = "a world entity";
}

/// A skill (`scripts/skills/skill`).
pub(crate) struct SkillKind;
impl ObjectKind for SkillKind {
	const CLASS: &'static str = "scripts/skills/skill";
	const NAME: &'static str = "a skill";
}

pub(crate) type TacticalEntity = ScriptObject<Tactical>;
pub(crate) type Actor = ScriptObject<ActorKind>;
pub(crate) type WorldEntity = ScriptObject<World>;
pub(crate) type Skill = ScriptObject<SkillKind>;

/// A script object argument of kind `K` (see [the module docs](self)).
pub(crate) struct ScriptObject<K: ObjectKind> {
	/// The value as the script passed it (the table, or the `WeakTableRef`).
	pub value: SqStrongRef,
	/// The identity to look the entity up by: the table's (a `WeakTableRef`'s target's,
	/// or, once its target is gone, its own, which no entity has).
	pub identity: i64,
	kind: PhantomData<K>,
}

impl<K: ObjectKind> FromArg for ScriptObject<K> {
	const MASK: &'static str = "t|x";

	fn from_arg(vm: &SQVM, value: SqStrongRef) -> Result<Self, String> {
		let target = target(vm, &value, K::NAME)?;
		let identity = match &target {
			Some(table) => {
				let t = table.as_table(vm).expect("a table");
				let class = class_of(&t);
				if !derives_from(t, class_name_hash(K::CLASS)) {
					return Err(format!("expected {} ({}), got {class}", K::NAME, K::CLASS));
				}
				table.identity()
			}
			None => value.identity(),
		};
		Ok(ScriptObject { value, identity, kind: PhantomData })
	}
}

/// The table an object argument stands for: the table itself, or a `WeakTableRef`'s
/// (none once it is gone). `name` is what the error calls the object expected.
fn target(vm: &SQVM, value: &SqStrongRef, name: &str) -> Result<Option<SqStrongRef>, String> {
	if value.kind() == SqObjectType::Table {
		return Ok(Some(value.clone()));
	}
	if !is_weak_table_ref(vm, value) {
		return Err(format!("expected {name} or a WeakTableRef to one, got an instance of another class"));
	}
	match value.get_member::<SqStrongRef>(vm, "WeakTable") {
		// Its table is gone: no entity.
		None => Ok(None),
		Some(t) if t.kind() == SqObjectType::Null => Ok(None),
		Some(t) if t.kind() == SqObjectType::Table => Ok(Some(t)),
		Some(t) => {
			let got = format!("{:?}", t.kind()).to_lowercase();
			Err(format!("expected {name}, got a WeakTableRef to a {got}"))
		}
	}
}

/// What an error calls the class of object `table`.
fn class_of(table: &SqTable) -> String {
	table.get::<String>("ClassName").map_or("a table of no script class".to_string(), |c| format!("a '{c}'"))
}

/// A roster's member as an argument: the unit's table, or a `WeakTableRef` to it. Unlike
/// a [`ScriptObject`], its class isn't the test: a roster holds whatever its `create`
/// made, and vanilla's casualty roster holds `player_corpse_stub`s, a class with no
/// parent. So the test is the roster host's, [`Self::not_a_unit`] for an object it has
/// no unit for.
pub(crate) struct RosterUnit {
	/// The unit's table (a `WeakTableRef`'s target); none once a `WeakTableRef`'s is
	/// gone, which is no unit.
	pub table: Option<SqStrongRef>,
}

impl RosterUnit {
	/// The error for an object the roster host has no unit for, unless it is a battle
	/// entity by its class (one the host has let go of, which is in no roster).
	pub fn not_a_unit(vm: &SQVM, table: &SqStrongRef) -> Result<(), String> {
		let Some(t) = table.as_table(vm) else { return Ok(()) };
		let class = class_of(&t);
		if derives_from(t, class_name_hash(Tactical::CLASS)) {
			return Ok(());
		}
		Err(format!("expected a unit (one a roster's create() or Tactical.spawnEntity made), got {class}"))
	}
}

impl FromArg for RosterUnit {
	const MASK: &'static str = "t|x";

	fn from_arg(vm: &SQVM, value: SqStrongRef) -> Result<Self, String> {
		Ok(RosterUnit { table: target(vm, &value, "a unit")? })
	}
}

/// Whether the object `table`'s class is the class with this `ClassNameHash` or derives
/// from it (`isKindOf`'s walk: each level of the chain carries its class's hash).
fn derives_from(table: SqTable, hash: i64) -> bool {
	let mut level = Some(table);
	while let Some(t) = level {
		if t.get::<i64>("ClassNameHash") == Some(hash) {
			return true;
		}
		level = t.delegate();
	}
	false
}

/// Whether `value` is an instance of the scripts' `::WeakTableRef` (or a subclass).
fn is_weak_table_ref(vm: &SQVM, value: &SqStrongRef) -> bool {
	SqTable::root(vm)
		.get::<SqStrongRef>("WeakTableRef")
		.is_some_and(|class| value.is_instance_of(vm, &class))
}

/// The identity a native should look an entity up by: the value's own, or, for a
/// `WeakTableRef`, the referenced table's. For values that aren't arguments (a stored
/// entity); an argument is a [`ScriptObject`].
pub(crate) fn unit_identity(vm: &SQVM, value: &SqStrongRef) -> i64 {
	if value.kind() == SqObjectType::Instance && is_weak_table_ref(vm, value) {
		return value
			.get_member::<SqStrongRef>(vm, "WeakTable")
			.filter(|t| t.as_table(vm).is_some())
			.map_or_else(|| value.identity(), |t| t.identity());
	}
	value.identity()
}

#[cfg(test)]
mod tests {
	use squirrel::{SQVM, SqTable};

	use super::{Actor, RosterUnit, TacticalEntity, WorldEntity};
	use crate::hash::class_name_hash;

	#[test]
	fn an_entity_is_an_object_of_its_kind_or_a_weak_table_ref_to_one() {
		let mut vm = SQVM::new(1024);
		vm.register("actor", |a: Actor| a.identity);
		vm.register("tactical", |a: TacticalEntity| a.identity);
		vm.register("world", |a: WorldEntity| a.identity);
		vm.register("unit", |vm: &SQVM, u: RosterUnit| match u.table {
			Some(t) => RosterUnit::not_a_unit(vm, &t).map(|()| Some(t.identity())),
			None => Ok(None),
		});
		let mut root = SqTable::root(&vm);
		for (name, path) in [
			("ENTITY", "scripts/entity/tactical/entity"),
			("ACTOR", "scripts/entity/tactical/actor"),
			("HUMAN", "scripts/entity/tactical/human"),
			("PARTY", "scripts/entity/world/party"),
			("WORLD_ENTITY", "scripts/entity/world/world_entity"),
		] {
			root.set(name, class_name_hash(path));
		}
		vm.run_script(
			r#"
			// An object as the class system builds it: a level per class, each with its
			// class's hash, delegating to its parent's level.
			function object(hashes, name)
			{
				local level = null;
				foreach (h in hashes)
				{
					local next = { ClassNameHash = h, ClassName = name };
					if (level != null) next.setdelegate(level);
					level = next;
				}
				return level;
			}
			// As vanilla's scripts/tools/weak_table_ref.nut defines it (the part that matters).
			::WeakTableRef <- class {
				WeakTable = null;
				constructor(_t) { if (_t != null) this.WeakTable = _t.weakref(); }
			};
			class ModRef extends ::WeakTableRef {}
			class Other { WeakTable = null; }

			local human = object([ENTITY, ACTOR, HUMAN], "human");
			local tree = object([ENTITY], "tree");
			local party = object([WORLD_ENTITY, PARTY], "party");
			function err(f) { try { f(); } catch (e) { return e; } return null; }

			assert(actor(human) == tactical(human));
			assert(actor(::WeakTableRef(human)) == actor(human));  // a WeakTableRef is its table
			assert(actor(ModRef(human)) == actor(human));          // a subclass of it too
			assert(tactical(tree) != null && world(party) != null);
			local gone = ::WeakTableRef(object([ENTITY, ACTOR], "dead"));
			assert(actor(gone) != actor(human));                   // its table is gone: no entity's

			assert(err(@() actor(tree)) == "parameter 1: expected an actor (scripts/entity/tactical/actor), got a 'tree'");
			assert(err(@() tactical(party)) == "parameter 1: expected a tactical entity (scripts/entity/tactical/entity), got a 'party'");
			assert(err(@() world(human)) == "parameter 1: expected a world entity (scripts/entity/world/world_entity), got a 'human'");
			assert(err(@() actor({})) == "parameter 1: expected an actor (scripts/entity/tactical/actor), got a table of no script class");
			assert(err(@() actor(::WeakTableRef(tree))) == "parameter 1: expected an actor (scripts/entity/tactical/actor), got a 'tree'");
			local odd = ::WeakTableRef(null);
			odd.WeakTable = 5;
			assert(err(@() actor(odd)) == "parameter 1: expected an actor, got a WeakTableRef to a integer");
			assert(err(@() actor(Other())) == "parameter 1: expected an actor or a WeakTableRef to one, got an instance of another class");
			assert(err(@() actor(5)) == "parameter 1 has an invalid type 'integer' ; expected: 'table|instance'");

			// A roster's unit: its class isn't the test (the host's records are); without
			// a record, only a battle entity by class passes.
			assert(unit(human) == actor(human) && unit(::WeakTableRef(human)) == actor(human));
			assert(unit(tree) == tactical(tree));
			assert(unit(gone) == null);                            // its table is gone: no unit
			local stub = { ClassNameHash = 1, ClassName = "player_corpse_stub" };
			assert(err(@() unit(stub)) == "expected a unit (one a roster's create() or Tactical.spawnEntity made), got a 'player_corpse_stub'");
			assert(err(@() unit(party)) == "expected a unit (one a roster's create() or Tactical.spawnEntity made), got a 'party'");
			assert(err(@() unit(Other())) == "parameter 1: expected a unit or a WeakTableRef to one, got an instance of another class");
			"#,
			"entity",
		)
		.expect("entity arguments");
	}
}
