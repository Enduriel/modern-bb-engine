//! The engine's vanilla fixes (`squirrel_bb::VanillaFixes`) in a battle, not on copies of
//! the functions: a campaign's company fights bandits headless, the AI playing both
//! sides (the company's units without the behaviours that leave the battle, so they
//! fight it out), once with every fix on and once with them off (the engine's default,
//! as the original). On their own scripts: `vanilla_fixes.rs`.
//!
//! - `blood_decal_arguments`: the blood decals actors' wounds leave (`actor.spawnBloodDecals`)
//!   come out mirrored about half the time with the fix, never without; their flags are
//!   0 either way here (the original reads the bool it gets there as garbage; this
//!   engine as no flags), so `tile.clear(flags)` keeps them and `tile.clear()` takes them.
//! - `ai_armor_priority`: `behavior.queryTargetValue`'s armour term for an agent whose
//!   armour priority is above 1, measured on a bandit's agent against a brother whose
//!   armour is set from none to heavy: the formula with the fix, truncated without.
//! - `thresh_ally_penalty`: a bandit with a two-handed flail, two brothers and a fellow
//!   bandit around him: `ai_attack_thresh.getBestTarget` scores the thresh lower for the
//!   ally in its arc by the formula's penalty with the fix, not at all without.
//! - With every fix on, the whole battle runs to its end and back to the world map
//!   without a script error.
//!
//! Skips without the Steam install.

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use bb_engine::{harness, tactical_player as player};
use squirrel_bb::VanillaFixes;

/// A scripted battle against bandits, the AI fighting for the company too.
const SETUP: &str = r#"
::__offerBattle <- function()
{
	::World.State.m.IsAutosaving = false;
	local st = ::World.State.get();
	local p = st.getLocalCombatProperties(st.getPlayer().getPos(), true);
	p.Entities = [];
	p.Parties = [];
	p.TerrainTemplate = "tactical.plains";
	p.CombatID = "Player";
	::Const.World.Common.addUnitsToCombat(p.Entities, ::Const.World.Spawn.BanditRaiders, 40, ::World.FactionManager.getFactionOfType(::Const.FactionType.Bandits).getID());
	st.startScriptedCombat(p, true, true, true);
};
::__autoplayFight = true;
::__autoplayDieAsPlayers = true;
"#;

/// The company's units, handed to the AI, stand and fight: their agents lose the
/// behaviours that leave the battle (retreat off the map, flee).
const STAND: &str = r#"
foreach (bro in ::Tactical.Entities.getInstancesOfFaction(::Const.Faction.Player))
{
	local agent = bro.getAIAgent();
	agent.removeBehavior(::Const.AI.Behavior.ID.Retreat);
	agent.removeBehavior(::Const.AI.Behavior.ID.Flee);
}
"#;

const PLACED: &str = "(\"State\" in ::Tactical) && ::Tactical.State != null && ::Tactical.TurnSequenceBar.getActiveEntity() != null";
const ENDED: &str = "(\"State\" in ::Tactical) && ::Tactical.State != null && ::Tactical.State.isBattleEnded()";

/// The armour term of `queryTargetValue`, measured: a bandit's agent rates a brother
/// whose armour (body + head) is set to each of `armours`, at armour priority 1 (neither
/// branch), at `priority`, and at 1 with the bravery weight one higher. The term is
/// what `priority` adds, divided by the factor the score is multiplied by afterwards
/// (which the bravery step measures: it adds `1 - bravery / 100` before it). The random
/// weight is 0 and the bandit's armour damage multiplier 1, so the priority is exactly
/// `priority`. Answers `armour:term` pairs.
const ARMOR_TERM: &str = r#"
(function( _priority, _armours ) {
	local bandits = ::World.FactionManager.getFactionOfType(::Const.FactionType.Bandits).getID();
	local e = ::Tactical.Entities.getInstancesOfFaction(bandits)[0];
	local target = ::Tactical.Entities.getInstancesOfFaction(::Const.Faction.Player)[0];
	local agent = e.getAIAgent();
	local props = agent.getProperties();
	local b = ::new("scripts/ai/tactical/behaviors/ai_attack_default");
	b.setAgent(agent);
	local saved = [props.TargetPriorityArmorMult, props.TargetPriorityRandomMult, props.TargetPriorityBraveryMult, e.getCurrentProperties().DamageArmorMult];
	local tp = target.getCurrentProperties();
	local savedArmor = [tp.Armor[::Const.BodyPart.Body], tp.Armor[::Const.BodyPart.Head], tp.ArmorMult[::Const.BodyPart.Body], tp.ArmorMult[::Const.BodyPart.Head]];
	props.TargetPriorityRandomMult = 0.0;
	e.getCurrentProperties().DamageArmorMult = 1.0;
	local out = "";
	foreach (a in _armours)
	{
		tp.Armor[::Const.BodyPart.Body] = a - a / 3;
		tp.Armor[::Const.BodyPart.Head] = a / 3;
		tp.ArmorMult[::Const.BodyPart.Body] = 1.0;
		tp.ArmorMult[::Const.BodyPart.Head] = 1.0;
		props.TargetPriorityArmorMult = 1.0;
		local plain = b.queryTargetValue(e, target, null);
		props.TargetPriorityArmorMult = _priority;
		local with = b.queryTargetValue(e, target, null);
		props.TargetPriorityArmorMult = 1.0;
		props.TargetPriorityBraveryMult = saved[2] + 1.0;
		local brave = b.queryTargetValue(e, target, null);
		props.TargetPriorityBraveryMult = saved[2];
		local factor = (brave - plain) / (1.0 - tp.Bravery / 100.0);
		out += (out == "" ? "" : " ") + a + ":" + ((with - plain) / factor);
	}
	props.TargetPriorityArmorMult = saved[0];
	props.TargetPriorityRandomMult = saved[1];
	e.getCurrentProperties().DamageArmorMult = saved[3];
	tp.Armor[::Const.BodyPart.Body] = savedArmor[0];
	tp.Armor[::Const.BodyPart.Head] = savedArmor[1];
	tp.ArmorMult[::Const.BodyPart.Body] = savedArmor[2];
	tp.ArmorMult[::Const.BodyPart.Head] = savedArmor[3];
	return out;
})
"#;

/// The thresh with an ally in its arc: a bandit (given a two-handed flail) on a free
/// spot of the map, two brothers next to him and a fellow bandit too, all moved there
/// at once (`teleport` at speed 0). `getBestTarget`'s score and the behaviour's own
/// evaluation with the ally there, then with him back where he stood; and the penalty
/// the formula gives. The random weight is 0, so scores repeat. Answers
/// `with without penalty evaluated_with evaluated_without`.
const THRESH: &str = r#"
(function() {
	local bandits = ::World.FactionManager.getFactionOfType(::Const.FactionType.Bandits).getID();
	local foes = ::Tactical.Entities.getInstancesOfFaction(bandits);
	local bros = ::Tactical.Entities.getInstancesOfFaction(::Const.Faction.Player);
	local e = foes[0], ally = foes[1], p1 = bros[0], p2 = bros[1];
	local size = ::Tactical.getMapSize();
	local centre = null;
	for (local x = 4; x < size.X - 4 && centre == null; x++)
		for (local y = 4; y < size.Y - 4 && centre == null; y++)
		{
			local t = ::Tactical.getTileSquare(x, y);
			if (!t.IsEmpty) continue;
			local ok = true;
			for (local i = 0; i < 6 && ok; i++)
				ok = t.hasNextTile(i) && t.getNextTile(i).IsEmpty && t.getNextTile(i).Level == t.Level;
			if (ok) centre = t;
		}
	if (centre == null) throw "no free spot";
	local nav = ::Tactical.getNavigator();
	local moveTo = function( _u, _t ) { if (!nav.teleport(_u, _t, null, null, false, 0.0)) throw "teleport refused"; };
	local allyFrom = ally.getTile();
	moveTo(e, centre);
	moveTo(p1, centre.getNextTile(0));
	moveTo(p2, centre.getNextTile(1));
	moveTo(ally, centre.getNextTile(3));
	local items = e.getItems();
	foreach (slot in [::Const.ItemSlot.Mainhand, ::Const.ItemSlot.Offhand])
	{
		local it = items.getItemAtSlot(slot);
		if (it != null) items.unequip(it);
	}
	if (!items.equip(::new("scripts/items/weapons/two_handed_flail"))) throw "no flail";
	local skill = e.getSkills().getSkillByID("actives.thresh");
	if (skill == null) throw "no thresh";
	local agent = e.getAIAgent();
	local props = agent.getProperties();
	local random = props.TargetPriorityRandomMult;
	props.TargetPriorityRandomMult = 0.0;
	local b = agent.findBehavior(::Const.AI.Behavior.ID.Thresh);
	if (b == null)
	{
		b = ::new("scripts/ai/tactical/behaviors/ai_attack_thresh");
		agent.addBehavior(b);
	}
	local with = b.getBestTarget(e, skill).Score;
	local evalWith = b.onEvaluate(e);
	local penalty = ::Math.maxf(0.0, 1.0 - props.TargetPriorityHittingAlliesMult - ally.getCurrentProperties().getMeleeDefense() * 0.01) * ally.getCurrentProperties().TargetAttractionMult;
	moveTo(ally, allyFrom);
	local without = b.getBestTarget(e, skill).Score;
	local evalWithout = b.onEvaluate(e);
	props.TargetPriorityRandomMult = random;
	return with + " " + without + " " + penalty + " " + evalWith + " " + evalWithout;
})()
"#;

/// A blood decal on a battle tile: `(col, row, brush, mirrored, flags)`.
type Decal = (i64, i64, String, bool, i64);

/// What a battle showed.
struct Battle {
	/// `(armour, term)` from [`ARMOR_TERM`] at priority 2 and at 1.125.
	armor_terms: Vec<(f64, Vec<(f64, f64)>)>,
	/// [`THRESH`]'s numbers.
	thresh: Vec<f64>,
	/// The blood decals spawned during the battle.
	decals: Vec<Decal>,
	/// After clearing one decal's tile of every flag, then of everything: was it there?
	/// `None` without decals.
	cleared: Option<(bool, bool)>,
	/// Script errors reported along the way.
	errors: Vec<String>,
	result: Option<i64>,
}

/// A folder of its own for the test's saves, removed again by `Drop`.
struct Folder(PathBuf);

impl Drop for Folder {
	fn drop(&mut self) {
		let _ = std::fs::remove_dir_all(&self.0);
	}
}

fn blood_decals(engine: &harness::GameEngine, brushes: &[String]) -> Vec<Decal> {
	engine
		.tactical_scene()
		.tiles
		.iter()
		.flat_map(|t| t.details.iter().map(move |d| (t, d)))
		.filter(|(_, d)| brushes.contains(&d.brush))
		.map(|(t, d)| (t.col, t.row, d.brush.clone(), d.mirrored, d.flags))
		.collect()
}

/// `after` without what `before` had (as multisets).
fn spawned(before: &[Decal], after: &[Decal]) -> Vec<Decal> {
	let mut left: HashMap<&Decal, usize> = HashMap::new();
	for d in before {
		*left.entry(d).or_default() += 1;
	}
	after
		.iter()
		.filter(|d| match left.get_mut(d) {
			Some(n) if *n > 0 => {
				*n -= 1;
				false
			}
			_ => true,
		})
		.cloned()
		.collect()
}

fn floats(text: &str) -> Vec<f64> {
	text.split(' ').map(|v| v.parse().unwrap_or_else(|e| panic!("{v} in {text}: {e}"))).collect()
}

fn armor_terms(engine: &harness::GameEngine, priority: f64) -> Vec<(f64, f64)> {
	let text = player::eval_string(engine, &format!("({ARMOR_TERM})({priority}, [0, 60, 125, 200, 300, 600, 1000])"))
		.unwrap()
		.unwrap();
	text.split(' ')
		.map(|pair| {
			let (a, t) = pair.split_once(':').unwrap();
			(a.parse().unwrap(), t.parse().unwrap())
		})
		.collect()
}

fn fight(fixes: VanillaFixes, test: &str) -> Option<Battle> {
	let dir = Path::new(harness::STEAM_DATA_DIR);
	if !dir.exists() {
		harness::skip(format!("{} not present", dir.display()));
		return None;
	}
	let folder = Folder(Path::new(env!("CARGO_TARGET_TMPDIR")).join(test));
	let _ = std::fs::remove_dir_all(&folder.0);
	let mut engine = harness::open_install_with(dir, move |c| c.vanilla_fixes = fixes).expect("open install");
	let errors: Rc<RefCell<Vec<String>>> = Rc::default();
	let sink = errors.clone();
	engine.vm_mut().set_runtime_error_handler(move |e| sink.borrow_mut().push(squirrel_bb::terminal_text(e)));
	engine.saves().set_directory(folder.0.clone());
	harness::boot_menu(&engine).expect("boot the menu");
	harness::prepare_new_campaign(&engine, "rust-engine-test").expect("prepare the campaign");
	harness::start_new_campaign(&engine).expect("startNewCampaign");
	harness::install_autoplay(&engine).expect("autoplay");
	harness::run_past_intro(&engine).expect("past the intro");
	engine.run_script(SETUP, "setup").expect("setup");
	let brushes: Vec<String> = player::eval_string(
		&engine,
		"(function() { local s = []; foreach (l in ::Const.BloodDecals) foreach (b in l) s.push(b); return s.reduce(@(a, b) a + \" \" + b); })()",
	)
	.unwrap()
	.unwrap()
	.split(' ')
	.map(str::to_string)
	.collect();
	engine.run_script("::__autoplayEngage = true; ::__offerBattle();", "engage").expect("engage");

	const TACTICAL: &str = "TacticalFromWorldState";
	let is = |cond: &str| player::eval_i64(&engine, &format!("({cond}) ? 1 : 0")).unwrap() == Some(1);
	let (mut fought, mut start, mut end) = (false, None, None);
	let mut armor = Vec::new();
	let mut thresh = Vec::new();
	let mut cleared = None;
	for frame in 0..60_000 {
		harness::run_frame(&engine, 1000.0 / 60.0).unwrap_or_else(|e| panic!("frame {frame}: {e}"));
		let states = engine.root_state().state_names();
		if !states.iter().any(|s| s == TACTICAL) {
			if fought {
				break;
			}
			continue;
		}
		fought = true;
		if start.is_none() && is(PLACED) {
			engine.run_script(STAND, "stand").expect("stand");
			start = Some(blood_decals(&engine, &brushes));
			armor = vec![(2.0, armor_terms(&engine, 2.0)), (1.125, armor_terms(&engine, 1.125))];
			thresh = floats(&player::eval_string(&engine, THRESH).unwrap().unwrap());
		}
		if start.is_some() && end.is_none() && is(ENDED) {
			let after = blood_decals(&engine, &brushes);
			let new = spawned(start.as_ref().unwrap(), &after);
			// One of them, through its tile: every flag the game has, then everything.
			if let Some((col, row, brush, mirrored, _)) = new.first().cloned() {
				let there = |engine: &harness::GameEngine| {
					blood_decals(engine, &brushes).iter().any(|d| (d.0, d.1, &d.2, d.3) == (col, row, &brush, mirrored))
				};
				let tile = format!("::Tactical.getTileSquare({col}, {row})");
				engine
					.run_script(&format!("local f = 0; foreach (v in ::Const.Tactical.DetailFlag) f = f | v; {tile}.clear(f);"), "clear flags")
					.expect("clear flags");
				let kept = there(&engine);
				engine.run_script(&format!("{tile}.clear();"), "clear").expect("clear");
				cleared = Some((kept, there(&engine)));
			}
			end = Some(new);
		}
	}
	assert!(fought && start.is_some(), "the battle never started");
	let states = engine.root_state().state_names();
	assert!(!states.iter().any(|s| s == TACTICAL), "the battle never ended: {states:?}");
	assert!(states.iter().any(|s| s == "WorldState"), "not back on the world map: {states:?}");
	let result = squirrel::SqTable::root(engine.vm()).get::<i64>("__lastCombatResult");
	let errors = errors.borrow().clone();
	Some(Battle {
		armor_terms: armor,
		thresh,
		decals: end.expect("the battle's end seen"),
		cleared,
		errors,
		result,
	})
}

/// The armour term as the formula says: with the fix `|1 - armour / 500 * priority| / 2`,
/// without it the integer `abs` of that, truncated first.
fn expected_term(armour: f64, priority: f64, fixed: bool) -> f64 {
	let inner = 1.0 - armour / 500.0 * priority;
	if fixed { inner.abs() * 0.5 } else { (inner.trunc()).abs() * 0.5 }
}

fn report(what: &str, b: &Battle) {
	let mirrored = b.decals.iter().filter(|d| d.3).count();
	eprintln!(
		"{what}: result {:?}; {} blood decals spawned, {mirrored} mirrored, flags {:?}; cleared {:?}; armour terms {:?}; thresh {:?}; {} errors",
		b.result,
		b.decals.len(),
		b.decals.iter().map(|d| d.4).collect::<std::collections::BTreeSet<_>>(),
		b.cleared,
		b.armor_terms,
		b.thresh,
		b.errors.len()
	);
}

fn check_armor_terms(b: &Battle, fixed: bool) {
	for (priority, terms) in &b.armor_terms {
		for &(armour, term) in terms {
			let want = expected_term(armour, *priority, fixed);
			assert!((term - want).abs() < 1e-4, "priority {priority}, armour {armour}: term {term}, the formula {want} (fixes {fixed})");
		}
	}
}

#[test]
fn with_the_fixes_a_battle_shows_them() {
	let Some(b) = fight(VanillaFixes::all(), "vanilla_fixes_battle_on") else { return };
	report("fixes on", &b);
	assert!(b.errors.is_empty(), "script errors:\n{}", b.errors.join("\n"));
	assert!(matches!(b.result, Some(r) if r != 0), "no combat result: {:?}", b.result);

	// Blood decals: mirrored about half the time, no flags, cleared only by clear().
	let n = b.decals.len();
	let mirrored = b.decals.iter().filter(|d| d.3).count();
	assert!(n >= 20, "too few blood decals to tell: {:?}", b.decals);
	let share = mirrored as f64 / n as f64;
	assert!((0.25..=0.75).contains(&share), "{mirrored} of {n} mirrored");
	assert!(b.decals.iter().all(|d| d.4 == 0), "flags: {:?}", b.decals);
	assert_eq!(b.cleared, Some((true, false)), "kept by clear(flags), taken by clear()");

	// The armour term follows the formula, and differs between light and heavy armour.
	check_armor_terms(&b, true);
	let at = |a: f64| b.armor_terms[0].1.iter().find(|t| t.0 == a).unwrap().1;
	assert!(at(60.0) > at(200.0), "light armour scores higher than heavy: {:?}", b.armor_terms);

	// The thresh: the ally in its arc costs the formula's penalty.
	let (with, without, penalty) = (b.thresh[0], b.thresh[1], b.thresh[2]);
	assert!(penalty > 0.1, "a penalty to see: {:?}", b.thresh);
	assert!((without - with - penalty).abs() < 1e-4, "thresh {with} with the ally, {without} without, penalty {penalty}");
	assert!(b.thresh[3] < b.thresh[4], "the behaviour scores lower with the ally: {:?}", b.thresh);
}

#[test]
fn without_the_fixes_a_battle_is_the_originals() {
	let Some(b) = fight(VanillaFixes::default(), "vanilla_fixes_battle_off") else { return };
	report("fixes off", &b);
	assert!(b.errors.is_empty(), "script errors:\n{}", b.errors.join("\n"));

	assert!(b.decals.len() >= 20, "too few blood decals to tell: {:?}", b.decals);
	assert!(b.decals.iter().all(|d| !d.3), "never mirrored: {:?}", b.decals);
	assert!(b.decals.iter().all(|d| d.4 == 0), "the bool reads as no flags here: {:?}", b.decals);
	assert_eq!(b.cleared, Some((true, false)));

	check_armor_terms(&b, false);

	let (with, without) = (b.thresh[0], b.thresh[1]);
	assert!((with - without).abs() < 1e-9, "no penalty: {:?}", b.thresh);
	assert!((b.thresh[3] - b.thresh[4]).abs() < 1e-9, "the behaviour's score unchanged: {:?}", b.thresh);
}
