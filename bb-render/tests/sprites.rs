//! The sprite program on a real GPU: a 2 x 2 test atlas drawn through a frame quad
//! lands right side up (atlases are stored upside down, as bbrusher packs them), and
//! alpha blends over the background, onto transparency as the original's does. Skips
//! when no GPU adapter is available.

use bb_assets::{BrushFrame, Image};
use bb_render::sprite::{ADDITIVE, Quad, SceneUniforms, SpriteRenderer};
use bb_render::world::{Look, frame_quad};
use bb_render::{Gpu, GpuTexture, RenderTarget};

const RED: [u8; 4] = [255, 0, 0, 255];
const GREEN: [u8; 4] = [0, 255, 0, 255];
const BLUE: [u8; 4] = [0, 0, 255, 255];
const CLEAR: [u8; 4] = [255, 255, 255, 0];

fn pixel(image: &Image, x: u32, y: u32) -> [u8; 4] {
	let i = ((y * image.width + x) * 4) as usize;
	image.rgba[i..i + 4].try_into().unwrap()
}

#[test]
fn atlases_draw_right_side_up_and_blend() {
	let gpu = match Gpu::headless() {
		Ok(gpu) => gpu,
		Err(e) => {
			bb_engine::harness::skip(&e);
			return;
		}
	};
	// As stored: the first row is the bottom of the picture.
	let atlas = Image {
		width: 2,
		height: 2,
		rgba: [RED, GREEN, BLUE, CLEAR].concat(),
	};
	let texture = GpuTexture::upload(&gpu, "test atlas", &atlas);
	// A 2 x 2 world quad centred on the origin, covering the whole atlas, drawn one
	// texel per pixel so every pixel centre is a texel centre (no filtering blend).
	let frame = BrushFrame {
		name: String::new(),
		uv: [0.0, 1.0, 0.0, 1.0],
		rect: [-1.0, 1.0, -1.0, 1.0],
	};
	let quad = frame_quad(&frame, [0.0, 0.0], Look::PLAIN);

	let renderer = SpriteRenderer::new(&gpu);
	let target = RenderTarget::new(&gpu, 2, 2);
	let scene = SceneUniforms::centered([0.0, 0.0], 2.0, 2.0);
	renderer.draw(
		&gpu,
		&target,
		&scene,
		Some([0.0, 0.0, 0.0, 1.0]),
		&[quad],
		&[&texture],
	);
	let image = target.read(&gpu).expect("read back");

	// The atlas's second row (blue, clear) shows on top, its first (red, green) below.
	assert_eq!(pixel(&image, 0, 0), [0, 0, 255, 255], "top left is blue");
	assert_eq!(
		pixel(&image, 1, 1),
		[0, 255, 0, 255],
		"bottom right is green"
	);
	assert_eq!(pixel(&image, 0, 1), [255, 0, 0, 255], "bottom left is red");
	// The clear texel leaves the black background (alpha 0 contributes nothing).
	assert_eq!(
		&pixel(&image, 1, 0)[..3],
		&[0, 0, 0],
		"top right shows the background"
	);
}

#[test]
fn onto_transparency_alpha_is_kept_and_colour_premultiplied() {
	let gpu = match Gpu::headless() {
		Ok(gpu) => gpu,
		Err(e) => {
			bb_engine::harness::skip(&e);
			return;
		}
	};
	let atlas = Image {
		width: 1,
		height: 1,
		rgba: vec![255, 0, 0, 128],
	};
	let texture = GpuTexture::upload(&gpu, "test atlas", &atlas);
	let frame = BrushFrame {
		name: String::new(),
		uv: [0.0, 1.0, 0.0, 1.0],
		rect: [-1.0, 1.0, -1.0, 1.0],
	};
	let quad = frame_quad(&frame, [0.0, 0.0], Look::PLAIN);
	let renderer = SpriteRenderer::new(&gpu);
	let target = RenderTarget::new(&gpu, 2, 2);
	let scene = SceneUniforms::centered([0.0, 0.0], 2.0, 2.0);
	renderer.draw(&gpu, &target, &scene, Some([0.0; 4]), &[quad], &[&texture]);
	let image = target.read(&gpu).expect("read back");
	// glBlendFuncSeparate(SRC_ALPHA, ONE_MINUS_SRC_ALPHA, ONE, ONE_MINUS_SRC_ALPHA), as
	// the original draws portraits: alpha 128, not 128 x 128 / 255.
	assert_eq!(pixel(&image, 0, 0), [128, 0, 0, 128]);
}

#[test]
fn an_additive_quad_adds_and_the_next_one_blends_again() {
	let gpu = match Gpu::headless() {
		Ok(gpu) => gpu,
		Err(e) => {
			bb_engine::harness::skip(&e);
			return;
		}
	};
	let white = GpuTexture::upload(
		&gpu,
		"white",
		&Image {
			width: 1,
			height: 1,
			rgba: vec![255; 4],
		},
	);
	let quad = |[left, right]: [f32; 2], color: [u8; 4], flags: u32| Quad {
		texture: 0,
		corners: [[left, 1.0], [right, 1.0], [right, -1.0], [left, -1.0]],
		uv: [[0.0, 1.0], [1.0, 1.0], [1.0, 0.0], [0.0, 0.0]],
		color,
		corner_colors: None,
		overlay: [0; 4],
		factor: 0.0,
		saturation: 1.0,
		flags,
		level: 0,
	};
	// The battle hover hex's colour, added over both pixels; then an opaque red over the
	// right one, blended as any sprite.
	let quads = [quad([-1.0, 1.0], [0x33, 0x33, 0x33, 255], ADDITIVE), quad([0.0, 1.0], RED, 1)];
	let renderer = SpriteRenderer::new(&gpu);
	let target = RenderTarget::new(&gpu, 2, 1);
	let scene = SceneUniforms::centered([0.0, 0.0], 2.0, 2.0);
	renderer.draw(&gpu, &target, &scene, Some([0.4, 0.4, 0.4, 1.0]), &quads, &[&white]);
	let image = target.read(&gpu).expect("read back");
	// 0.4 of 255 is 102; adding 0x33 (51) makes 153.
	assert_eq!(&pixel(&image, 0, 0)[..3], &[153, 153, 153]);
	assert_eq!(&pixel(&image, 1, 0)[..3], &RED[..3]);
}
