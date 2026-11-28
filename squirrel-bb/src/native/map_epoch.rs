//! Which map a script's handle into a map belongs to.
//!
//! A tile object (a battle's or the world's) and a path are a map plus indices into its
//! tiles. When a map's tiles are replaced (the scene cleared, resized or loaded), what
//! scripts still hold from before points into a map that no longer exists: its indices may
//! be past the new map's end, or name whatever tile now sits there.
//!
//! The original keeps raw pointers into the tiles it frees, so it has nothing to match
//! here; we refuse instead. Each map has an epoch, moved on whenever its tiles are
//! replaced, and each handle carries the epoch it was made in. A native given a handle
//! from another epoch raises a script error saying so, and never indexes with it: one
//! integer compare per use.

/// A map's epoch: the map counts them, a handle keeps the one it was made in.
#[derive(Clone, Copy, PartialEq, Eq, Default, Debug)]
pub(crate) struct MapEpoch(u32);

impl MapEpoch {
	/// The map's tiles were replaced: every handle made until now is stale. (Wrapping: a
	/// handle kept through four billion new maps would be taken for live again.)
	pub(crate) fn advance(&mut self) {
		self.0 = self.0.wrapping_add(1);
	}

	/// The epoch as a number (for a script table that stands for a handle).
	pub(crate) fn get(self) -> u32 {
		self.0
	}

	/// `Ok` while a handle made in this epoch belongs to the map, which is at `live`; else
	/// the error `native` raises for its `what` (a tile, a path).
	#[inline]
	pub(crate) fn check(self, live: MapEpoch, native: &str, what: &str) -> Result<(), String> {
		if self == live { Ok(()) } else { Err(stale(native, what)) }
	}
}

/// The error for a stale handle.
#[cold]
pub(crate) fn stale(native: &str, what: &str) -> String {
	format!("{native}: the {what} belongs to a map that no longer exists (the scene was cleared, resized or loaded since)")
}

#[cfg(test)]
mod tests {
	use super::MapEpoch;

	#[test]
	fn a_handle_is_live_until_the_map_moves_on() {
		let mut map = MapEpoch::default();
		let handle = map;
		assert_eq!(handle.check(map, "T.f", "tile"), Ok(()));
		map.advance();
		assert_eq!(
			handle.check(map, "T.f", "tile"),
			Err("T.f: the tile belongs to a map that no longer exists (the scene was cleared, resized or loaded since)".to_string())
		);
		assert_eq!(map.check(map, "T.f", "tile"), Ok(()));
	}
}
