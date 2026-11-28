//! Roster ids (`World.createRoster`/`getRoster`/`deleteRoster`) are the original's: 32
//! bits, every value an id of its own. Its script integers are 32-bit and its roster map
//! is keyed by the id as a `u32` (`0x4f43d0` compares unsigned), apart from the
//! player's, the guests' and the temporary rosters, and a save keeps every created
//! roster under those 32 bits.
//!
//! So an id a mod makes with `::toHash` works here as it does there: a negative one (a
//! string's hash, for half of all strings) is a roster like any other, listed and saved,
//! and none of them is the company's; one past 32 bits (a table's hash here, an address)
//! names the roster of its low 32 bits, which is what a flag keeps of it through a save
//! (Stronghold keeps its base's roster id, `toHash(this)`, in a flag).
//!
//! Skips without the Steam install.

use std::path::Path;

use bb_engine::{harness, tactical_player as player};
use squirrel_bb::SaveFormat;

/// Run a check script that returns "" when everything holds, else what didn't.
fn check(engine: &harness::GameEngine, what: &str, script: &str) {
	let wrong = player::eval_string(engine, &format!("(function() {{ local wrong = []; {script}; return wrong.len() == 0 ? \"\" : wrong.reduce(@(a, b) a + \"; \" + b); }})()"))
		.unwrap_or_else(|e| panic!("{what}: {e}"))
		.unwrap_or_default();
	assert_eq!(wrong, "", "{what}");
}

/// A roster with one recruit under the id the flag `BbProbeWide` holds (past 32 bits,
/// bit 31 set), and one under a negative id.
const SETUP: &str = r#"
	::World.Flags.set("BbProbeWide", 17466668011282);   // 0xFE2_C68ACF12
	local wide = ::World.createRoster(::World.Flags.get("BbProbeWide"));
	local a = wide.create("scripts/entity/tactical/player");
	a.setStartValuesEx(::Const.CharacterVillageBackgrounds);
	local negative = ::World.createRoster(-123456);
	local b = negative.create("scripts/entity/tactical/player");
	b.setStartValuesEx(::Const.CharacterVillageBackgrounds);
	::__probeNames <- [a.getName(), b.getName()];
"#;

/// What must hold of those rosters, before a save and after its load.
const ROSTERS: &str = r#"
	local names = ::__probeNames;
	local only = function(roster, name) {
		return roster.getSize() == 1 && roster.getAll()[0].getName() == name;
	};
	if (!only(::World.getRoster(::World.Flags.get("BbProbeWide")), names[0])) wrong.push("the roster under the flag's id (" + ::World.Flags.get("BbProbeWide") + ")");
	// Its low 32 bits, as the original's 32-bit integer and unsigned.
	if (!only(::World.getRoster(-963981550), names[0])) wrong.push("the wide id's roster under its 32 bits");
	if (!only(::World.getRoster(3330985746), names[0])) wrong.push("the wide id's roster under its 32 bits, unsigned");
	if (!only(::World.getRoster(-123456), names[1])) wrong.push("the roster under a negative id");
	// Every created roster is listed, in the order of its id as a u32.
	local listed = [];
	foreach (r in ::World.getAllRosters())
		if (r.getSize() == 1 && names.find(r.getAll()[0].getName()) != null) listed.push(r.getAll()[0].getName());
	if (listed.len() != 2 || listed[0] != names[0] || listed[1] != names[1]) wrong.push("getAllRosters lists " + listed.len() + " of the two, or out of order");
	// No id is the company's, the guests' or a battle's roster.
	local company = ::World.getPlayerRoster().getSize();
	if (company == 0) wrong.push("no company");
	for (local id = -1; id >= -8; id--)
	{
		if (::World.getRoster(id).getSize() != 0) wrong.push("roster " + id + " has members");
		::World.deleteRoster(id);
	}
	if (::World.getPlayerRoster().getSize() != company) wrong.push("deleteRoster of a small negative id emptied the company");
"#;

#[test]
fn roster_ids_are_32_bits_and_survive_a_save() {
	let dir = Path::new(harness::STEAM_DATA_DIR);
	if !dir.exists() {
		bb_engine::harness::skip(format!("{} not present", dir.display()));
		return;
	}
	let engine = harness::open_install(dir).expect("open install");
	harness::boot_menu(&engine).expect("boot the menu");
	harness::prepare_new_campaign(&engine, "rust-engine-test").expect("prepare the campaign");
	harness::start_new_campaign(&engine).expect("startNewCampaign");
	engine.run_script(SETUP, "rosters").expect("the rosters");
	check(&engine, "before a save", ROSTERS);

	// The original's layout (the ids as its 32 bits), then our own.
	for (format, what) in [(SaveFormat::Original, "loaded from the original's layout"), (SaveFormat::Own, "loaded from our own layout")] {
		engine.saves().set_format(format);
		engine.run_script("::World.State.saveCampaign(\"bb_probe_roster_ids\"); ::World.Flags.set(\"BbProbeUnsaved\", true);", "save").expect("save");
		// The world state loads nothing within 4 s of its last load (or its start).
		for _ in 0..300 {
			harness::run_frame(&engine, 1000.0 / 60.0).expect("frame");
		}
		engine.run_script("::World.State.loadCampaign(\"bb_probe_roster_ids\");", "load").expect("load");
		check(&engine, what, &format!("if (::World.Flags.has(\"BbProbeUnsaved\")) wrong.push(\"nothing was loaded\"); {ROSTERS}"));
	}
}
