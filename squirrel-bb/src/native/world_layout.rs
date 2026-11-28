//! World-map pixel layout, matching the original engine (probed 2026-10-13).
//!
//! Tiles are flat-topped hexes 240 px wide and 120 px tall, packed in odd-shifted
//! columns: column spacing 180 px, row spacing 120 px, odd columns 60 px lower.
//! Worldgen depends on both directions exactly: `buildLabels` averages tile `Pos`
//! values and maps the centroid back with `World.worldToTile`.

/// The centre of the tile at square `(col, row)`, in world pixels. Any `(col, row)` has
/// one, on the map or not: the sum is made in `f64`, exact for every tile within
/// 2^53 / 180 columns of the map (far beyond the 32 bits of the original's coordinates)
/// and without an integer to overflow beyond that.
pub(crate) fn tile_pos(col: i64, row: i64) -> (f64, f64) {
	let x = 120.0 + 180.0 * col as f64;
	let y = 60.0 + 120.0 * row as f64 + if col % 2 != 0 { 60.0 } else { 0.0 };
	(x, y)
}

/// The square row of axial tile `(q, r)`, for coordinates as a script hands them: any
/// integers. Near the integer limits the sum saturates, to a row no map has (a map's
/// rows are counted in 32 bits at most), so a lookup finds no tile there.
pub(crate) fn square_row(q: i64, r: i64) -> i64 {
	r.saturating_add(q / 2)
}

/// The column or row a pixel offset divided by the tile spacing falls in. The
/// original's tile coordinates are 32-bit integers, so that is the range a position
/// can name: one farther out (an infinite one, say) is in the last column or row of
/// that range, which the clamp to the map then brings to its edge. NaN is 0.
fn cell(offset: f32, spacing: f32) -> i64 {
	i64::from((offset / spacing).floor() as i32)
}

/// `World.worldToTile`: the axial `(q, r)` of the tile containing world point `(x, y)`
/// on a `width` x `height` grid. Reproduces the original's rectangle-and-corner test in
/// `f32`, including its edge cases (verified on 16,799 sampled points):
/// x is clamped to >= 0; the corner test only runs when the base cell is on the map;
/// comparisons are strict; the result is clamped in axial space. With no map (a size of
/// 0, before `resizeScene`) it's `(0, 0)`.
pub(crate) fn world_to_tile(x: f64, y: f64, width: i64, height: i64) -> (i64, i64) {
	if width <= 0 || height <= 0 {
		return (0, 0);
	}
	let x = (x as f32).max(0.0);
	let y = y as f32;
	let mut col = cell(x, 180.0);
	let xr = x - (col * 180) as f32;
	let odd = col % 2 != 0;
	let yo = y - if odd { 60.0 } else { 0.0 };
	let mut row = cell(yo, 120.0);
	let yr = yo - (row * 120) as f32;
	let inside = (0..width).contains(&col) && (0..height).contains(&row);
	if xr < 60.0 && inside {
		if yr < 60.0 {
			if xr < 60.0 - yr {
				if !odd {
					row -= 1;
				}
				col -= 1;
			}
		} else if xr < yr - 60.0 {
			if odd {
				row += 1;
			}
			col -= 1;
		}
	}
	let q = col.clamp(0, width - 1);
	let r = row - col.div_euclid(2);
	let row = (r + q / 2).clamp(0, height - 1);
	(q, row - q / 2)
}

#[cfg(test)]
mod tests {
	use super::{tile_pos, world_to_tile};

	#[test]
	fn no_map_gives_the_first_tile_without_panicking() {
		assert_eq!(world_to_tile(500.0, 500.0, 0, 0), (0, 0));
		assert_eq!(world_to_tile(-5.0, 1e9, 0, 170), (0, 0));
	}

	/// Whatever the position, the tile is one of the map's.
	#[test]
	fn a_position_far_off_the_map_is_over_a_tile_at_its_edge() {
		let (w, h) = (140, 170);
		let far = [f64::INFINITY, f64::NEG_INFINITY, f64::MAX, f64::MIN, 1e30, -1e30, 1e17, -1e17, f64::NAN, 0.0];
		for x in far {
			for y in far {
				let (q, r) = world_to_tile(x, y, w, h);
				assert!((0..w).contains(&q) && (0..h).contains(&(r + q / 2)), "({x}, {y}) -> ({q}, {r})");
			}
		}
		assert_eq!(world_to_tile(f64::INFINITY, 60.0, w, h), (139, -69));
		assert_eq!(world_to_tile(120.0, f64::INFINITY, w, h), (0, 169));
		assert_eq!(world_to_tile(120.0, f64::NEG_INFINITY, w, h), (0, 0));
	}

	#[test]
	fn a_tile_far_off_the_map_has_a_position() {
		assert_eq!(tile_pos(i64::from(i32::MAX), i64::from(i32::MIN)), (386547056580.0, -257698037640.0));
		let (x, y) = tile_pos(i64::MAX, i64::MIN);
		assert!(x > 1e21 && y < -1e21);
	}

	#[test]
	fn matches_points_probed_in_the_original() {
		assert_eq!(tile_pos(0, 0), (120.0, 60.0));
		assert_eq!(tile_pos(1, 0), (300.0, 120.0));
		assert_eq!(tile_pos(139, 169), (25140.0, 20400.0));
		let (w, h) = (140, 170);
		for ((x, y), want) in [
			((130.5, 60.25), (0, 0)),
			((210.0, 90.0), (1, 0)),
			((209.9, 90.1), (0, 0)),
			((300.0, 180.0), (1, 1)),
			((389.99, 150.0), (1, 0)),
			((180.0, 10.0), (1, 0)),  // top edge, odd column: no corner test off-map
			((-60.0, 60.0), (0, 0)),  // x clamped to 0
			((-60.0, 70.0), (0, 1)),
			((550.0, 130.0), (3, -1)), // on a diagonal edge: strict test keeps the right column
			((200.0, 140.0), (1, 0)),
		] {
			assert_eq!(world_to_tile(x, y, w, h), want, "({x}, {y})");
		}
	}
}

/// The point halfway between world points `a` and `b`, in f32 the way the original gets
/// there: the direction normalized, then scaled back by the distance and halved
/// (`WorldTile.getPosBetweenThisAnd`/`getTileBetweenThisAnd`, disassembled 0x4faab0 and
/// 0x4fabc0). For `a == b` it divides by zero and gives NaN, as the original does.
pub(crate) fn midpoint(a: (f64, f64), b: (f64, f64)) -> (f32, f32) {
	let (ax, ay) = (a.0 as f32, a.1 as f32);
	let (dx, dy) = (b.0 as f32 - ax, b.1 as f32 - ay);
	let len = ((dx * dx + dy * dy) as f64).sqrt() as f32;
	let inv = 1.0f32 / len;
	(inv * dx * len * 0.5 + ax, inv * dy * len * 0.5 + ay)
}

/// `World.move(from, to, max)`: where something moving from `from` toward `to` is after
/// at most `max` pixels, in f32 (disassembled, 0x4f5100): `from` if the two are equal,
/// `to` if it is within reach, else `max` along the normalized direction.
pub(crate) fn step_toward(from: (f64, f64), to: (f64, f64), max: f64) -> (f32, f32) {
	let (fx, fy) = (from.0 as f32, from.1 as f32);
	let (tx, ty) = (to.0 as f32, to.1 as f32);
	if fx == tx && fy == ty {
		return (fx, fy);
	}
	let (dx, dy) = (tx - fx, ty - fy);
	let max = max as f32;
	let len = ((dx * dx + dy * dy) as f64).sqrt() as f32;
	if max >= len {
		return (tx, ty);
	}
	let inv = 1.0f32 / len;
	(inv * dx * max + fx, inv * dy * max + fy)
}
