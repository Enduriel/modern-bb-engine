//! The engine's vanilla fixes (`squirrel_bb::VanillaFixes`) against small copies of the
//! functions they fix: with the bug, each applies and the function then behaves as
//! fixed; already fixed by hand, each says so and leaves it alone; changed past
//! recognition, each says that and leaves it alone, also when a mod's copy keeps the
//! calls a fix looks for but changes what they're called on or with. None stops the
//! script loading, and none is an error. The game's own scripts:
//! `bb-engine/tests/vanilla_fixes.rs`.

use std::collections::HashMap;

use squirrel::SqTable;
use squirrel_bb::{Engine, FixOutcome, LoadedScript, NativeConfig, ScriptSource, VanillaFixes};

/// Scripts as source text by path.
struct Scripts(HashMap<&'static str, String>);

impl ScriptSource for Scripts {
	fn load(&self, path: &str) -> Option<LoadedScript> {
		self.0.get(path).map(|s| LoadedScript::Source(s.as_bytes().to_vec()))
	}
	fn list_prefix(&self, _prefix: &str) -> Option<Vec<String>> {
		None
	}
}

/// The fixed scripts, each function as vanilla has it with `max`/`abs` (`{max}`,
/// `{abs}`), the blood decals' arguments, and `seed` after each seed written.
fn scripts(max: &str, abs: &str, decal_args: &str, seed: &str) -> HashMap<&'static str, String> {
	HashMap::from([
		(
			"scripts/factions/faction",
			format!(
				"::faction <- {{ m = {{ PlayerRelation = 0.0 }},
					function addPlayerRelationEx( _r, _reason = \"\" ) {{
						this.m.PlayerRelation = ::Math.minf(100.0, ::Math.{max}(0.0, this.m.PlayerRelation + _r));
					}} }};"
			),
		),
		(
			"scripts/states/world/asset_manager",
			format!(
				"::assets <- {{ m = {{ MoralReputation = 50.0, Ammo = 0, ArmorParts = 0, Medicine = 0 }},
					function addMoralReputation( _f ) {{
						this.m.MoralReputation = ::Math.minf(100.0, ::Math.{max}(0.0, this.m.MoralReputation + _f));
					}}
					function onDeserialize( _in ) {{
						this.m.Ammo = ::Math.{max}(0, _in.readF32());
						this.m.ArmorParts = ::Math.{max}(0, _in.readF32());
						this.m.Medicine = ::Math.{max}(0, _in.readF32());
					}} }};"
			),
		),
		(
			"scripts/ai/tactical/behaviors/ai_attack_thresh",
			format!(
				"::thresh <- {{ function getBestTarget( _relief ) {{
					local relief = _relief;
					return ::Math.{max}(0, 1.0 - 0.1 - relief);
				}} }};"
			),
		),
		(
			"scripts/ai/tactical/behavior",
			format!(
				"::behavior <- {{ function queryTargetValue( _armor ) {{
					local armorPriority = 1.0;
					return ::Math.{abs}(1.0 - _armor / 500.0 * armorPriority);
				}} }};"
			),
		),
		(
			"scripts/entity/tactical/actor",
			format!(
				"::actor <- {{ function spawnBloodDecals( _tile ) {{
					local decal = \"blood\";
					_tile.spawnDetail(decal, {decal_args});
					_tile.spawnDetail(decal, {decal_args});
				}} }};"
			),
		),
		(
			"scripts/entity/world/settlement",
			format!(
				"::settlement <- {{ m = {{ ShopSeed = 16777217.0 * 3, RosterSeed = 7.0 }},
					function onSerialize( _out ) {{
						_out.writeI32(this.m.ShopSeed{seed});
						_out.writeI32(this.m.RosterSeed{seed});
					}} }};"
			),
		),
	])
}

const BUG_DECAL_ARGS: &str = "::Math.rand(0, 1) == 0, false, 0";
const FIXED_DECAL_ARGS: &str = "0, ::Math.rand(0, 1) == 0, false";

fn engine(scripts: HashMap<&'static str, String>, fixes: VanillaFixes) -> Engine<Scripts> {
	let config = NativeConfig { vanilla_fixes: fixes, ..NativeConfig::default() };
	let mut engine = Engine::with_config(Scripts(scripts), &config);
	engine.vm_mut().set_print_handler(|_| {});
	for script in [
		"scripts/factions/faction",
		"scripts/states/world/asset_manager",
		"scripts/ai/tactical/behaviors/ai_attack_thresh",
		"scripts/ai/tactical/behavior",
		"scripts/entity/tactical/actor",
		"scripts/entity/world/settlement",
	] {
		engine.include(script).unwrap_or_else(|e| panic!("{script}: {e}"));
	}
	engine
}

fn string(engine: &Engine<Scripts>, code: &str) -> String {
	engine.run_script(&format!("::out <- ({code}).tostring();"), "read").unwrap_or_else(|e| panic!("{code}: {e}"));
	SqTable::root(engine.vm()).get::<String>("out").expect("a string")
}

/// What the functions do: the relation and moral reputation after a change, the stocks
/// after a load, the thresh penalty, the armour term, the blood decals' arguments, the
/// seeds' types as written.
fn behaviour(engine: &Engine<Scripts>) -> Vec<String> {
	let calls = [
		"(function() { ::faction.m.PlayerRelation = 47.67; ::faction.addPlayerRelationEx(5.0); return ::faction.m.PlayerRelation; })()",
		"(function() { ::assets.m.MoralReputation = 50.5; ::assets.addMoralReputation(1); return ::assets.m.MoralReputation; })()",
		"(function() { ::assets.onDeserialize({ readF32 = @() 2.5 }); return ::assets.m.Ammo + \",\" + ::assets.m.ArmorParts + \",\" + ::assets.m.Medicine; })()",
		"::thresh.getBestTarget(0.3)",
		"::behavior.queryTargetValue(200)",
		"(function() {
			local got = [];
			::Math.seedRandom(1);
			::actor.spawnBloodDecals({ spawnDetail = function( _d, _flags, _mirrored, _fade ) { got.push(typeof _flags + \" \" + typeof _mirrored + \" \" + _fade); } });
			return got[0];
		})()",
		"(function() { local got = []; ::settlement.onSerialize({ writeI32 = @(_v) got.push(typeof _v) }); return got[0] + \" \" + got[1]; })()",
	];
	calls.iter().map(|c| string(engine, c)).collect()
}

fn outcomes(engine: &Engine<Scripts>) -> HashMap<String, FixOutcome> {
	engine.modules().vanilla_fixes().into_iter().collect()
}

const IDS: [&str; 7] = [
	"blood_decal_arguments",
	"ai_armor_priority",
	"thresh_ally_penalty",
	"relation_fraction",
	"moral_reputation_fraction",
	"stocks_fraction_on_load",
	"town_seeds_whole",
];

#[test]
fn with_the_bug_each_fix_applies() {
	let buggy = || scripts("max", "abs", BUG_DECAL_ARGS, "");
	let off = engine(buggy(), VanillaFixes::default());
	assert!(outcomes(&off).is_empty(), "off by default");
	assert_eq!(
		behaviour(&off),
		["52", "51", "2,2,2", "0", "0", "bool bool 0", "float float"],
		"the bugs, as the original has them"
	);

	let fixed = engine(buggy(), VanillaFixes::all());
	let got = outcomes(&fixed);
	for id in IDS {
		assert_eq!(got.get(id), Some(&FixOutcome::Applied), "{id}: {got:?}");
	}
	assert_eq!(
		behaviour(&fixed),
		["52.67", "51.5", "2.5,2.5,2.5", "0.6", "0.6", "integer bool false", "integer integer"]
	);
	assert!(fixed.modules().transpiler_errors().is_empty(), "{:?}", fixed.modules().transpiler_errors());
}

#[test]
fn already_fixed_is_left_alone_with_a_warning() {
	let engine = engine(scripts("maxf", "absf", FIXED_DECAL_ARGS, ".tointeger()"), VanillaFixes::all());
	let got = outcomes(&engine);
	for id in IDS {
		assert_eq!(got.get(id), Some(&FixOutcome::AlreadyFixed), "{id}: {got:?}");
	}
	assert!(engine.modules().transpiler_errors().is_empty());
	let skips = engine.modules().transpiler_skips();
	assert!(skips.iter().all(|s| s.starts_with("Vanilla fix ") && s.contains("already fixed")), "{skips:?}");
}

#[test]
fn changed_past_recognition_is_left_alone_with_a_warning() {
	// No max/maxf, no abs/absf, spawnDetail with other arguments, the seeds through
	// arithmetic instead of a call.
	let engine = engine(scripts("min", "fabs", "1, true, true", " + 0"), VanillaFixes::all());
	let got = outcomes(&engine);
	for id in IDS {
		assert!(matches!(got.get(id), Some(FixOutcome::NotRecognised(_))), "{id}: {got:?}");
	}
	assert!(engine.modules().transpiler_errors().is_empty());
}

#[test]
fn a_fix_can_be_turned_off_by_id() {
	let fixes = VanillaFixes { on: true, off: vec!["relation_fraction".to_string()] };
	let engine = engine(scripts("max", "abs", BUG_DECAL_ARGS, ""), fixes);
	let got = outcomes(&engine);
	assert_eq!(got.get("relation_fraction"), None);
	assert_eq!(got.get("moral_reputation_fraction"), Some(&FixOutcome::Applied));
	assert_eq!(behaviour(&engine)[0], "52", "the relation fix is off");
}

/// The copies with the bug, with `from` replaced by `to` in `path`'s (a mod's own copy
/// of the script, changed).
fn modded(path: &'static str, from: &str, to: &str) -> HashMap<&'static str, String> {
	let mut scripts = scripts("max", "abs", BUG_DECAL_ARGS, "");
	let text = scripts.get_mut(path).expect("a fixed script");
	assert!(text.contains(from), "{path} has no {from:?}");
	*text = text.replace(from, to);
	scripts
}

const FACTION: &str = "scripts/factions/faction";
const ASSETS: &str = "scripts/states/world/asset_manager";
const THRESH: &str = "scripts/ai/tactical/behaviors/ai_attack_thresh";
const BEHAVIOR: &str = "scripts/ai/tactical/behavior";
const ACTOR: &str = "scripts/entity/tactical/actor";
const SETTLEMENT: &str = "scripts/entity/world/settlement";

/// A mod's copy that keeps the calls a fix looks for (the same number of `max`/`abs`,
/// the same callee) but changes what the fix depends on: the object the method is
/// called on, the arguments, or a fix of its own made another way. Each fix leaves such
/// a copy alone and says it doesn't recognise it.
#[test]
fn a_copy_changed_where_the_fix_looks_is_not_recognised() {
	let cases: [(&str, &str, &str, &str); 13] = [
		// Another object's max/abs.
		("relation_fraction", FACTION, "::Math.max(0.0, this.m.PlayerRelation", "::Clamp.max(0.0, this.m.PlayerRelation"),
		("moral_reputation_fraction", ASSETS, "::Math.max(0.0, this.m.MoralReputation", "::Clamp.max(0.0, this.m.MoralReputation"),
		("stocks_fraction_on_load", ASSETS, "::Math.max(0, _in", "::Clamp.max(0, _in"),
		("thresh_ally_penalty", THRESH, "::Math.max(", "::Clamp.max("),
		("ai_armor_priority", BEHAVIOR, "::Math.abs(", "::Clamp.abs("),
		// Other arguments: deliberately whole numbers, another stock format.
		("relation_fraction", FACTION, "this.m.PlayerRelation + _r", "::Math.floor(this.m.PlayerRelation + _r)"),
		("moral_reputation_fraction", ASSETS, "this.m.MoralReputation + _f", "this.m.MoralReputation.tointeger() + _f"),
		("stocks_fraction_on_load", ASSETS, "_in.readF32()", "_in.readU16()"),
		// The bug fixed another way, keeping the integer call.
		("thresh_ally_penalty", THRESH, "::Math.max(0, 1.0 - 0.1 - relief)", "::Math.max(0, (1.0 - 0.1 - relief) * 100) / 100.0"),
		("ai_armor_priority", BEHAVIOR, "::Math.abs(1.0 - _armor / 500.0 * armorPriority)", "::Math.abs(100 - _armor / 5.0 * armorPriority) / 100.0"),
		// The non-rename fixes: other values in the decals' arguments, the seeds written
		// to something other than the save.
		("blood_decal_arguments", ACTOR, BUG_DECAL_ARGS, "::Math.rand(0, 1) == 0, true, 1"),
		("blood_decal_arguments", ACTOR, BUG_DECAL_ARGS, "_tile.isEmpty() == true, false, 0"),
		("town_seeds_whole", SETTLEMENT, "_out.writeI32", "::Log.writeI32"),
	];
	let mut wrong = Vec::new();
	for (id, path, from, to) in cases {
		let engine = engine(modded(path, from, to), VanillaFixes::all());
		let got = outcomes(&engine);
		if !matches!(got.get(id), Some(FixOutcome::NotRecognised(_))) {
			wrong.push(format!("{id}, {from:?} -> {to:?}: {:?}", got.get(id)));
		}
		assert!(engine.modules().transpiler_errors().is_empty(), "{:?}", engine.modules().transpiler_errors());
	}
	assert!(wrong.is_empty(), "patched or misreported:\n{}", wrong.join("\n"));
}

/// The same with the fix's own form: another object's `maxf` isn't the fix already made.
#[test]
fn another_objects_fixed_call_is_not_already_fixed() {
	let mut scripts = scripts("maxf", "absf", FIXED_DECAL_ARGS, ".tointeger()");
	let faction = scripts.get_mut(FACTION).unwrap();
	*faction = faction.replace("::Math.maxf(0.0,", "::Clamp.maxf(0.0,");
	let engine = engine(scripts, VanillaFixes::all());
	let got = outcomes(&engine);
	assert!(matches!(got.get("relation_fraction"), Some(FixOutcome::NotRecognised(_))), "{got:?}");
}

/// What a fix doesn't depend on may change: other code around the call, a zero written
/// as an integer, another call of the same method elsewhere (left as it is).
#[test]
fn a_copy_changed_elsewhere_still_applies() {
	let cases: [(&str, &str, &str, &str); 4] = [
		(
			"relation_fraction",
			FACTION,
			"this.m.PlayerRelation = ::Math.minf",
			"local before = this.m.PlayerRelation; ::print(\"relation \" + before); this.m.PlayerRelation = ::Math.minf",
		),
		("moral_reputation_fraction", ASSETS, "::Math.max(0.0, this.m.MoralReputation", "::Math.max(0, this.m.MoralReputation"),
		("stocks_fraction_on_load", ASSETS, "this.m.Ammo = ", "this.m.Money <- _in.readI32(); this.m.Ammo = "),
		("thresh_ally_penalty", THRESH, "local relief = _relief;", "local relief = _relief; this.Floor <- ::Math.max(1, 2);"),
	];
	for (id, path, from, to) in cases {
		let engine = engine(modded(path, from, to), VanillaFixes::all());
		let got = outcomes(&engine);
		assert_eq!(got.get(id), Some(&FixOutcome::Applied), "{id}, {from:?} -> {to:?}: {got:?}");
		assert!(engine.modules().transpiler_errors().is_empty(), "{:?}", engine.modules().transpiler_errors());
		if id == "thresh_ally_penalty" {
			// The penalty's max is renamed, the one before it isn't.
			assert_eq!(string(&engine, "::thresh.getBestTarget(0.3)"), "0.6");
			assert_eq!(string(&engine, "typeof ::thresh.Floor"), "integer");
		}
	}
}
