//! The game's dialogs and tooltips keep their layout at any UI scale: at a scale that
//! isn't a whole number of quarter steps (1.1, 1.2, 1.33…), a town shop still shows its
//! stash, its buttons and the shop's list side by side, and a tooltip's line with an icon
//! keeps its text beside the icon, as the original does (probed at 1.1: the three columns
//! on one row; a tooltip's rows 300px wide, each text at its icon's top). The shop's three columns (`48rem + 6.4rem + 48rem`) float
//! side by side in a dialog exactly as wide (`102.4rem`, a percentage of it inside).
//! Cutting the percentage down to whole CSS pixels under a zoom made the dialog a pixel
//! narrower than its columns, and the shop's list wrapped below, out of sight: the whole
//! right half of the marketplace was bare wood. A tooltip's row (`width: 100%` of its
//! 30rem column) came out 299px against its icon's 3rem and its text's 27rem, and every
//! line with an icon put its text below the icon.
//!
//! The tooltip is built from data shaped as a background's (a title, a description, two
//! lines with icons) and shown as the tooltip screen shows one.
//! The town screen is put on the main menu's page directly (its `register`, as its
//! connection does in a campaign) and shown without its animations: its layout is all
//! this checks. Skips without a Steam install.
//!
//! Run: `cargo test -p bb-ui --features cef --test ui_scale_layout_ui`
//!
//! A plain `main` (`harness = false`): Chromium re-runs this binary for its child
//! processes, and CEF can only start once per process.

use std::path::Path;
use std::process::ExitCode;

use bb_engine::harness::STEAM_DATA_DIR;
use bb_ui::host::{Echo, HostConfig, UiSession, goldens};
use bb_ui::json::Json;

#[path = "support/gpu_page.rs"]
mod gpu_page;

const NAME: &str = "shop_columns_and_tooltip_lines_keep_their_layout_at_any_ui_scale";

/// UI scales the shop's list and the tooltip's lines wrapped at (and one they never did).
const SCALES: [f64; 5] = [1.0, 1.1, 1.2, 1.33, 1.6];

/// The town screen's shop dialog, shown: its columns' boxes as
/// `[left, top, width, height]`, by class.
const SHOP_COLUMNS: &str = r#"(function () {
	var town = Screens.WorldTownScreen;
	if (town.mContainer === null) {
		town.register($('.root-screen'));
	}
	var shop = $('.world-town-screen > .l-shop-dialog-container');
	shop.parents().addBack().each(function () {
		if ($(this).css('display') === 'none') {
			$(this).removeClass('display-none').css('display', 'block');
		}
	});
	shop.removeClass('opacity-none');
	var out = {};
	shop.find('.content > .column').each(function () {
		var r = this.getBoundingClientRect();
		out[this.className.replace('column ', '')] = [r.left, r.top, r.width, r.height];
	});
	return JSON.stringify(out);
})()"#;

/// A tooltip shaped as a background's, shown: each line with an icon, as
/// `[icon left, icon top, text left, text top]`.
const TOOLTIP_LINES: &str = r#"(function () {
	var tooltip = Screens.TooltipScreen.mTooltipModule;
	var target = $('#ui-scale-layout-target');
	if (target.length === 0) {
		target = $('<div id="ui-scale-layout-target"/>').appendTo('body')
			.css({ position: 'absolute', left: '40%', top: '80%', width: '20px', height: '20px' });
	}
	tooltip.hideTooltip();
	tooltip.buildFromData([
		{ id: 1, type: 'title', text: 'Background: Historian' },
		{ id: 2, type: 'description', text: 'Chilled by dark events in the world, he stopped studying plants and began recording human history.' },
		{ id: 10, type: 'text', icon: 'ui/icons/xp_received.png', text: '[color=#135213]+15%[/color] Experience Gain' },
		{ id: 11, type: 'text', icon: 'ui/icons/special.png', text: "Has access to perks three tiers higher than this character's level." }
	], false, 'status-effect');
	tooltip.setupUITooltip(target, { contentType: 'status-effect' });
	var out = [];
	$('.tooltip-module .row').each(function () {
		var icon = $(this).children('.l-left-column')[0], text = $(this).children('.l-right-column')[0];
		if (icon && text) {
			var a = icon.getBoundingClientRect(), b = text.getBoundingClientRect();
			out.push([a.left, a.top, b.left, b.top]);
		}
	});
	return JSON.stringify(out);
})()"#;

fn ensure(condition: bool, what: impl std::fmt::Display) -> Result<(), String> {
	if condition { Ok(()) } else { Err(what.to_string()) }
}

fn columns(session: &UiSession) -> Result<[[f64; 4]; 3], String> {
	let text = match session.eval(SHOP_COLUMNS)? {
		Json::Str(text) => text,
		other => return Err(format!("the shop's columns: {}", other.to_text())),
	};
	let json = Json::parse(&text).map_err(|e| format!("{text}: {e}"))?;
	let column = |name: &str| -> Result<[f64; 4], String> {
		let Some(Json::Array(values)) = json.get(name) else {
			return Err(format!("no {name} column: {text}"));
		};
		let mut out = [0.0; 4];
		for (slot, value) in out.iter_mut().zip(values) {
			*slot = value.as_f64().ok_or_else(|| format!("{name}: {text}"))?;
		}
		Ok(out)
	};
	Ok([column("is-left")?, column("is-middle")?, column("is-right")?])
}

fn tooltip_lines(session: &UiSession) -> Result<Vec<[f64; 4]>, String> {
	let text = match session.eval(TOOLTIP_LINES)? {
		Json::Str(text) => text,
		other => return Err(format!("the tooltip's lines: {}", other.to_text())),
	};
	let Json::Array(lines) = Json::parse(&text).map_err(|e| format!("{text}: {e}"))? else {
		return Err(format!("the tooltip's lines: {text}"));
	};
	let mut out = Vec::new();
	for line in &lines {
		let Json::Array(values) = line else {
			return Err(format!("the tooltip's lines: {text}"));
		};
		let mut row = [0.0; 4];
		for (slot, value) in row.iter_mut().zip(values) {
			*slot = value.as_f64().ok_or_else(|| format!("the tooltip's lines: {text}"))?;
		}
		out.push(row);
	}
	Ok(out)
}

fn check(data_dir: &Path) -> Result<(), String> {
	let config = HostConfig { width: 2560, height: 1440, sink: Some(gpu_page::sink()?), ..HostConfig::default() };
	let session = UiSession::start(data_dir, config, Echo::Off)?;
	session.boot_menu()?;
	let mut wrong = Vec::new();
	for scale in SCALES {
		goldens::set_ui_scale(&session, scale)?;
		session.run_frames(1.0)?;
		let [left, middle, right] = columns(&session)?;
		// One row: the same top, each column starting where the one before it ends.
		let on_one_row = (middle[1] - left[1]).abs() < 0.5
			&& (right[1] - left[1]).abs() < 0.5
			&& (middle[0] - (left[0] + left[2])).abs() < 1.0
			&& (right[0] - (middle[0] + middle[2])).abs() < 1.0;
		if !on_one_row {
			wrong.push(format!("UI scale {scale}: stash {left:?}, buttons {middle:?}, shop {right:?}"));
		}
		let lines = tooltip_lines(&session)?;
		if lines.len() != 2 {
			wrong.push(format!("UI scale {scale}: the tooltip has {} lines with an icon, not 2", lines.len()));
		}
		// Each text beside its icon: at the icon's top, to its right.
		for [icon_left, icon_top, text_left, text_top] in lines {
			if (text_top - icon_top).abs() >= 0.5 || text_left <= icon_left {
				wrong.push(format!(
					"UI scale {scale}: a tooltip line's text at ({text_left}, {text_top}), its icon at ({icon_left}, {icon_top})"
				));
			}
		}
	}
	ensure(wrong.is_empty(), format!("the layout breaks:\n{}", wrong.join("\n")))
}

fn main() -> ExitCode {
	if let Some(code) = bb_ui::host::run_subprocess() {
		return ExitCode::from(code.clamp(0, 255) as u8);
	}
	// A runner's `--list` (cargo-nextest's), answered before a display starts.
	if let Some(code) = bb_engine::harness::list_case(NAME) {
		return code;
	}
	// Chromium paints the page through a display connection: a headless gamescope's.
	bb_ui::host::with_display(run_main)
}

fn run_main() -> ExitCode {
	let data_dir = Path::new(STEAM_DATA_DIR);
	if !data_dir.exists() {
		return bb_engine::harness::skip_case(NAME, format!("{STEAM_DATA_DIR} not present"));
	}
	match check(data_dir) {
		Ok(()) => {
			println!("test {NAME} ... ok");
			ExitCode::SUCCESS
		}
		Err(error) => {
			println!("test {NAME} ... FAILED\n{error}");
			ExitCode::FAILURE
		}
	}
}
