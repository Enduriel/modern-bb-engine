//! Which roster: one of the fixed ones, or one a script made by its id.
//!
//! The original keeps its created rosters (`World.createRoster`/`getRoster`) in a map
//! keyed by the id as a `u32` (`World+0x274`; `0x4f43d0` compares the keys unsigned),
//! and its script integers are 32-bit, so an id is its 32 bits, a negative one
//! included. The player's, the guests' and the temporary rosters are fields of their
//! own (`World+0x25c`, `+0x264`, `+0x26c`; the battle's are the scene's), so no id
//! names them.

/// A roster's key in the entity host.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(super) enum RosterKey {
	/// The company (`World.getPlayerRoster`).
	Player,
	/// The world's guests (`World.getGuestRoster`).
	Guests,
	/// A battle's casualties, survivors, retreated units and temporary units
	/// (`Tactical.get…Roster`).
	Casualties,
	Survivors,
	Retreated,
	Temporary,
	/// The world's own temporary roster (`World.getTemporaryRoster`), where events and
	/// contracts put the people they offer; a different roster from the battle's
	/// (disassembled: `World+0x26c` vs `Tactical+0x2cc`).
	WorldTemporary,
	/// A created roster, by its id (a faction's, a settlement's, a mod's). They order
	/// as the original's map does, by the id unsigned.
	Created(u32),
}

/// The fixed rosters with their codes in our own save layout.
const FIXED: [(RosterKey, i64); 7] = [
	(RosterKey::Player, -1),
	(RosterKey::Guests, -2),
	(RosterKey::Casualties, -3),
	(RosterKey::Survivors, -4),
	(RosterKey::Retreated, -5),
	(RosterKey::Temporary, -6),
	(RosterKey::WorldTemporary, -7),
];

impl RosterKey {
	/// The key of the created roster a script's `id` names: its low 32 bits (our
	/// script integers are 64-bit; a `toHash` of a table here is an address past 32
	/// bits, of which a flag saved with `writeI32` keeps as much).
	pub fn of_id(id: i64) -> Self {
		RosterKey::Created(id as u32)
	}

	/// Its code in our own save layout: -1 to -7 for the fixed rosters, a created
	/// one's id otherwise (never negative).
	pub fn code(self) -> i64 {
		match self {
			RosterKey::Created(id) => id.into(),
			fixed => FIXED.iter().find(|(key, _)| *key == fixed).expect("a fixed roster").1,
		}
	}

	/// The roster of a [`code`](Self::code). Saves from before ids were 32 bits kept a
	/// created roster's id whole: it reads as its 32 bits.
	pub fn from_code(code: i64) -> Self {
		FIXED.iter().find(|(_, c)| *c == code).map_or_else(|| Self::of_id(code), |(key, _)| *key)
	}
}

#[cfg(test)]
mod tests {
	use super::RosterKey;

	#[test]
	fn an_id_is_its_32_bits_and_never_a_fixed_roster() {
		assert_eq!(RosterKey::of_id(5), RosterKey::Created(5));
		assert_eq!(RosterKey::of_id(-1), RosterKey::Created(u32::MAX));
		assert_eq!(RosterKey::of_id(0xfe2_c68a_cf12), RosterKey::Created(0xc68a_cf12));
		assert_eq!(RosterKey::of_id(0xc68a_cf12u32 as i32 as i64), RosterKey::Created(0xc68a_cf12));
		// Created rosters order by the id unsigned, after the fixed ones.
		assert!(RosterKey::of_id(7) < RosterKey::of_id(-123456));
		assert!(RosterKey::WorldTemporary < RosterKey::of_id(0));
	}

	#[test]
	fn save_codes_round_trip() {
		for key in [RosterKey::Player, RosterKey::Guests, RosterKey::Temporary, RosterKey::WorldTemporary, RosterKey::Created(0), RosterKey::Created(u32::MAX)] {
			assert_eq!(RosterKey::from_code(key.code()), key);
		}
		assert_eq!(RosterKey::Player.code(), -1);
		// An id saved whole by an earlier build.
		assert_eq!(RosterKey::from_code(-123456), RosterKey::of_id(-123456));
	}
}
