//! The engine's own settings file. The original keeps its settings in `config.cfg`
//! (binary, its own layout); ours is a text file of `key = value` lines ([`file`]) in
//! the system's configuration folder ([`dir`]), never the original's, with the video
//! mode under `video.*` ([`video`]), what else the original keeps (gameplay, controls,
//! sound) under `gameplay.*`, `controls.*` and `audio.*` ([`game`]), and room for
//! engine-only options beside them.
//!
//! The player may write the file too, so it is read in the encodings their tools
//! write ([`encoding`]). A file that still can't be read is never written over: the
//! player is told ([`Settings::unreadable`]), and when bb next keeps a setting the file
//! is first set aside under another name ([`UNREADABLE`]). A save replaces the file
//! whole (written beside it, then renamed over it), so a crash or a power loss in the
//! middle leaves the old file, never half of one.

pub mod dir;
pub mod encoding;
pub mod file;
pub mod game;
pub mod video;

use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use squirrel_bb::{GameSettings, SavedSettings, VideoMode};

use file::SettingsText;

/// The settings file's name in its folder.
const FILE_NAME: &str = "settings.cfg";

/// The key of the data folder the player chose (or named by hand: the not-found window
/// tells them this key).
pub const CHOSEN_DATA_DIR: &str = "install.data_dir";

/// What a settings file that couldn't be read is renamed to (after its own name),
/// when bb writes its settings: the player's file, kept.
pub const UNREADABLE: &str = ".unreadable";

/// The settings file, where it is and what it says.
pub struct Settings {
	path: Option<PathBuf>,
	text: SettingsText,
	/// Why the file there couldn't be read, if it couldn't.
	unreadable: Option<String>,
}

/// What reading the file at a path gave.
enum Read {
	Text(SettingsText),
	/// No file there.
	Missing,
	/// One bb can't read, and why.
	Unreadable(String),
}

fn read(path: &Path) -> Read {
	match std::fs::read(path) {
		Ok(bytes) => match encoding::decode(&bytes) {
			Ok(text) => Read::Text(SettingsText::parse(&text)),
			Err(why) => Read::Unreadable(why),
		},
		Err(e) if e.kind() == std::io::ErrorKind::NotFound => Read::Missing,
		Err(e) => Read::Unreadable(format!("it couldn't be opened ({e})")),
	}
}

impl Settings {
	/// The settings at the system's place for them (see [`dir`]).
	pub fn load_default() -> Settings {
		Settings::load(dir::settings_dir().map(|d| d.join(FILE_NAME)))
	}

	/// The settings at `path` (none at all without a path); a file that's missing or
	/// unreadable is an empty one (see [`Settings::unreadable`]).
	pub fn load(path: Option<PathBuf>) -> Settings {
		let (text, unreadable) = match path.as_deref().map(read) {
			Some(Read::Text(text)) => (text, None),
			Some(Read::Unreadable(why)) => (SettingsText::default(), Some(why)),
			Some(Read::Missing) | None => (SettingsText::default(), None),
		};
		Settings { path, text, unreadable }
	}

	/// What to tell the player when the file is there but couldn't be read, so none of
	/// its settings are in use: where it is, why, and what becomes of it.
	pub fn unreadable(&self) -> Option<String> {
		let (path, why) = (self.path.as_deref()?, self.unreadable.as_deref()?);
		let kept = match aside_name(path) {
			Ok(aside) => format!(
				"If the game saves its settings first, this file is kept beside the new one as {}.",
				aside.file_name().unwrap_or(aside.as_os_str()).to_string_lossy()
			),
			Err(_) => "If the game saves its settings first, this file is kept beside the new one.".to_string(),
		};
		Some(format!(
			"The game's settings file couldn't be read, so the game starts without its settings (the \
			 game's folder, the saves' folder and the video mode it names):\n\n{}\n\n{why}.\n\nSave it as \
			 UTF-8 text and start the game again. {kept}",
			path.display()
		))
	}

	pub fn path(&self) -> Option<&Path> {
		self.path.as_deref()
	}

	/// The video mode to start in, with what the file leaves out from `start`.
	pub fn video_mode(&self, start: VideoMode) -> VideoMode {
		video::read(&self.text, start)
	}

	/// The gameplay, control and sound settings to start with; what the file leaves out
	/// is a fresh install's.
	pub fn game_settings(&self) -> GameSettings {
		game::read(&self.text, GameSettings::FRESH_INSTALL)
	}

	/// The GPU memory for textures, in MiB (`render.texture_budget_mib`), if the file
	/// sets one; otherwise it follows the GPU (`bb_render::Gpu::texture_budget`).
	pub fn texture_budget_mib(&self) -> Option<u64> {
		self.text.get("render.texture_budget_mib")?.parse().ok().filter(|&mib| mib > 0)
	}

	/// Whether the FPS display shows from the start (`ui.show_fps = true`); it doesn't
	/// by default, as in the original.
	pub fn show_fps(&self) -> bool {
		self.text.get("ui.show_fps").is_some_and(|v| matches!(v, "true" | "1" | "on" | "yes"))
	}

	/// The engine's fixes of bugs in the game's scripts (`squirrel_bb::VanillaFixes`): on
	/// unless `fixes.vanilla = false`; `fixes.vanilla_off` lists fixes to leave out, by id,
	/// separated by commas or spaces (`fixes.vanilla_off = relation_fraction`).
	pub fn vanilla_fixes(&self) -> squirrel_bb::VanillaFixes {
		let on = !self.text.get("fixes.vanilla").is_some_and(|v| matches!(v, "false" | "0" | "off" | "no"));
		let off = self
			.text
			.get("fixes.vanilla_off")
			.map(|v| v.split([',', ' ']).filter(|id| !id.is_empty()).map(str::to_string).collect())
			.unwrap_or_default();
		squirrel_bb::VanillaFixes { on, off }
	}

	/// Whether the game draws its mouse cursor into its frames, as the original does
	/// (`ui.software_cursor = true`), rather than have the system show it (the default:
	/// a mouse move then needs no frame drawn; see `game_cursor`).
	pub fn software_cursor(&self) -> bool {
		self.text.get("ui.software_cursor").is_some_and(|v| matches!(v, "true" | "1" | "on" | "yes"))
	}

	/// Whether a Retina Mac draws the world and battles at the display's pixels
	/// (`render.retina_world = true`), rather than at the game's screen's size enlarged
	/// pixel for pixel (the default: a quarter of the GPU's work; see `world_scale`).
	pub fn retina_world(&self) -> bool {
		self.text.get("render.retina_world").is_some_and(|v| matches!(v, "true" | "1" | "on" | "yes"))
	}

	/// The game's data folder the player chose when bb found none
	/// (`install.data_dir`; see `bb_app::install`).
	pub fn chosen_data_dir(&self) -> Option<PathBuf> {
		self.text.get(CHOSEN_DATA_DIR).filter(|v| !v.is_empty()).map(PathBuf::from)
	}

	/// The folder the player keeps the saves in (`saves.dir`; see `bb_app::saves`),
	/// if the file names one.
	pub fn saves_dir(&self) -> Option<PathBuf> {
		self.text.get(crate::saves::SAVES_DIR).filter(|v| !v.is_empty()).map(PathBuf::from)
	}

	/// Keep `dir` as the data folder the player chose, in the file at once.
	pub fn keep_chosen_data_dir(&mut self, dir: &Path) -> Result<(), String> {
		let text = dir.to_str().ok_or_else(|| format!("{} isn't valid UTF-8, which the settings file needs", dir.display()))?;
		self.update(|t| t.set(CHOSEN_DATA_DIR, text))
	}

	/// The release version the player chose to ignore in the update notice
	/// (`update.ignored_version`; see `bb_app::update_check`), if any.
	pub fn ignored_update(&self) -> Option<&str> {
		self.text.get(crate::update_check::IGNORED_VERSION).filter(|v| !v.is_empty())
	}

	/// Keep `version` as the one the player ignored, in the file at once.
	pub fn keep_ignored_update(&mut self, version: &str) -> Result<(), String> {
		self.update(|t| t.set(crate::update_check::IGNORED_VERSION, version))
	}

	/// Keep what the scripts saved (`Settings.save`), in the file at once.
	pub fn keep(&mut self, saved: &SavedSettings) -> Result<(), String> {
		self.update(|t| {
			video::write(t, &saved.video);
			game::write(t, &saved.game);
		})
	}

	/// Make `change` to the file as it is now, and save it. Read again first: other
	/// parts of bb keep their own keys in it meanwhile (the update notice's ignored
	/// version), and the player may have edited it, so what was read at the start would
	/// lose their lines. A file that can't be read is set aside first ([`UNREADABLE`]),
	/// never written over; if it can't be, nothing is written.
	fn update(&mut self, change: impl FnOnce(&mut SettingsText)) -> Result<(), String> {
		match self.path.as_deref().map(read) {
			Some(Read::Text(text)) => {
				self.text = text;
				self.unreadable = None;
			}
			Some(Read::Unreadable(why)) => {
				let path = self.path.as_deref().expect("the path that was read");
				let aside = set_aside(path).map_err(|e| format!("{} can't be read ({why}) and couldn't be set aside: {e}", path.display()))?;
				eprintln!("settings: {} couldn't be read ({why}): kept as {}", path.display(), aside.display());
				self.unreadable = None;
			}
			Some(Read::Missing) | None => {}
		}
		change(&mut self.text);
		self.save()
	}

	/// Write the file whole: beside it under a name of this write's own, then renamed
	/// over it, so it is either the old file or the new one at every moment. Through a
	/// link, the file it names is the one replaced.
	fn save(&self) -> Result<(), String> {
		static WRITES: AtomicU64 = AtomicU64::new(0);
		let Some(path) = &self.path else { return Ok(()) };
		if let Some(dir) = path.parent() {
			std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
		}
		let path = std::fs::canonicalize(path).unwrap_or_else(|_| path.clone());
		let write = WRITES.fetch_add(1, Ordering::Relaxed);
		let new = with_suffix(&path, &format!(".new-{}-{write}", std::process::id()));
		let written = (|| {
			let mut file = std::fs::File::create(&new)?;
			file.write_all(self.text.render().as_bytes())?;
			// On the disk before it takes the old file's place.
			file.sync_all()?;
			drop(file);
			std::fs::rename(&new, &path)
		})();
		written.map_err(|e| {
			let _ = std::fs::remove_file(&new);
			format!("{}: {e}", path.display())
		})
	}
}

/// `path` with `suffix` after its file name.
fn with_suffix(path: &Path, suffix: &str) -> PathBuf {
	let mut name = path.as_os_str().to_os_string();
	name.push(suffix);
	PathBuf::from(name)
}

/// The name the file at `path` is set aside under now ([`set_aside`]): its own with
/// [`UNREADABLE`] after it, and a number if files set aside before are still there.
fn aside_name(path: &Path) -> std::io::Result<PathBuf> {
	(1..1000)
		.map(|n| with_suffix(path, &if n == 1 { UNREADABLE.to_string() } else { format!("{UNREADABLE}-{n}") }))
		.find(|aside| !aside.exists())
		.ok_or_else(|| std::io::Error::other("too many files set aside already"))
}

/// Rename the file at `path` to [`aside_name`] (none set aside before is replaced); the
/// new name.
fn set_aside(path: &Path) -> std::io::Result<PathBuf> {
	let free = aside_name(path)?;
	std::fs::rename(path, &free)?;
	Ok(free)
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn saves_and_loads_the_video_mode() {
		let dir = std::env::temp_dir().join(format!("bb-settings-{}", std::process::id()));
		let path = dir.join("nested").join(FILE_NAME);
		let start = VideoMode::first_start(1920, 1080, 32);
		let mut settings = Settings::load(Some(path.clone()));
		assert_eq!(settings.video_mode(start), start, "no file yet");
		let mode = VideoMode {
			width: 1280,
			height: 720,
			fullscreen: false,
			..start
		};
		assert_eq!(settings.game_settings(), GameSettings::FRESH_INSTALL, "a fresh install's");
		let mut game = GameSettings::FRESH_INSTALL;
		game.set_gameplay("DontAutoEndTurns", true);
		game.volumes[0] = 0.5;
		settings.keep(&SavedSettings { video: mode, game }).expect("save");
		assert_eq!(Settings::load(Some(path.clone())).video_mode(start), mode);
		assert_eq!(Settings::load(Some(path.clone())).game_settings(), game);
		assert_eq!(Settings::load(Some(path.clone())).texture_budget_mib(), None, "the GPU's by default");
		let text = std::fs::read_to_string(&path).expect("the file") + "render.texture_budget_mib = 256\n";
		std::fs::write(&path, text).expect("write");
		assert_eq!(Settings::load(Some(path.clone())).texture_budget_mib(), Some(256));
		assert!(!Settings::load(Some(path.clone())).show_fps(), "no FPS display by default");
		let text = std::fs::read_to_string(&path).expect("the file") + "ui.show_fps = true\n";
		std::fs::write(&path, text).expect("write");
		assert!(Settings::load(Some(path.clone())).show_fps());
		assert!(!Settings::load(Some(path.clone())).software_cursor(), "the system shows the cursor by default");
		let text = std::fs::read_to_string(&path).expect("the file") + "ui.software_cursor = true\n";
		std::fs::write(&path, text).expect("write");
		assert!(Settings::load(Some(path.clone())).software_cursor());
		assert!(!Settings::load(Some(path.clone())).retina_world(), "the world at the screen's size by default");
		let text = std::fs::read_to_string(&path).expect("the file") + "render.retina_world = true\n";
		std::fs::write(&path, text).expect("write");
		assert!(Settings::load(Some(path.clone())).retina_world());
		assert_eq!(Settings::load(Some(path.clone())).chosen_data_dir(), None, "none chosen yet");
		let chosen = Path::new("/games/Battle Brothers/data");
		Settings::load(Some(path.clone())).keep_chosen_data_dir(chosen).expect("save");
		assert_eq!(Settings::load(Some(path.clone())).chosen_data_dir().as_deref(), Some(chosen));
		assert!(Settings::load(Some(path)).retina_world(), "the rest kept");
		let _ = std::fs::remove_dir_all(dir);
	}

	#[test]
	fn vanilla_fixes_are_on_unless_turned_off() {
		let dir = std::env::temp_dir().join(format!("bb-settings-fixes-{}", std::process::id()));
		let path = dir.join(FILE_NAME);
		std::fs::create_dir_all(&dir).expect("dir");
		let fixes = |text: &str| {
			std::fs::write(&path, text).expect("write");
			Settings::load(Some(path.clone())).vanilla_fixes()
		};
		assert_eq!(fixes(""), squirrel_bb::VanillaFixes::all(), "all of them by default");
		assert!(!fixes("fixes.vanilla = false\n").on);
		let some = fixes("fixes.vanilla_off = relation_fraction, town_seeds_whole\n");
		assert!(some.on);
		assert_eq!(some.off, ["relation_fraction", "town_seeds_whole"]);
		let _ = std::fs::remove_dir_all(dir);
	}

	#[test]
	fn keeps_the_ignored_update_beside_what_another_writer_keeps() {
		let dir = std::env::temp_dir().join(format!("bb-settings-ignored-{}", std::process::id()));
		let path = dir.join(FILE_NAME);
		// The game's settings, read at the start; the update notice's, its own.
		let mut game = Settings::load(Some(path.clone()));
		let mut notice = Settings::load(Some(path.clone()));
		assert_eq!(notice.ignored_update(), None);
		notice.keep_ignored_update("0.3.0").expect("save");
		let start = VideoMode::first_start(1920, 1080, 32);
		game.keep(&SavedSettings { video: start, game: GameSettings::FRESH_INSTALL }).expect("save");
		let read = Settings::load(Some(path.clone()));
		assert_eq!(read.ignored_update(), Some("0.3.0"), "the game's save kept it");
		assert_eq!(read.video_mode(VideoMode::DEFAULT), start);
		notice.keep_ignored_update("0.4.0").expect("save");
		assert_eq!(Settings::load(Some(path.clone())).ignored_update(), Some("0.4.0"));
		assert_eq!(Settings::load(Some(path)).video_mode(VideoMode::DEFAULT), start, "and the notice the game's");
		let _ = std::fs::remove_dir_all(dir);
	}

	/// A folder of the test's own, emptied.
	fn test_dir(name: &str) -> PathBuf {
		let dir = std::env::temp_dir().join(format!("bb-settings-{name}-{}", std::process::id()));
		let _ = std::fs::remove_dir_all(&dir);
		std::fs::create_dir_all(&dir).expect("dir");
		dir
	}

	/// A file the player wrote with a byte order mark (Notepad) or in UTF-16 (Windows
	/// PowerShell's `>`) is read, where its first key, or all of it, was once ignored;
	/// what bb keeps is added to it.
	#[test]
	fn a_file_with_a_byte_order_mark_or_in_utf16_is_read() {
		let dir = test_dir("encodings");
		let path = dir.join(FILE_NAME);
		let line = "install.data_dir = D:\\Games\\Battle Brothers\\data\r\n# mine\r\n";
		let marked: Vec<u8> = [0xEF, 0xBB, 0xBF].into_iter().chain(line.bytes()).collect();
		let utf16: Vec<u8> = [0xFF, 0xFE].into_iter().chain(line.encode_utf16().flat_map(u16::to_le_bytes)).collect();
		for bytes in [marked, utf16] {
			std::fs::write(&path, bytes).expect("write");
			let mut settings = Settings::load(Some(path.clone()));
			assert_eq!(settings.unreadable(), None);
			assert_eq!(settings.chosen_data_dir().as_deref(), Some(Path::new("D:\\Games\\Battle Brothers\\data")));
			settings.keep_ignored_update("0.3.0").expect("save");
			let kept = std::fs::read_to_string(&path).expect("UTF-8 now");
			assert_eq!(kept, "install.data_dir = D:\\Games\\Battle Brothers\\data\n# mine\nupdate.ignored_version = 0.3.0\n");
		}
		let _ = std::fs::remove_dir_all(dir);
	}

	/// A file bb can't read (here in an ANSI code page) is said to be so, and bb's own
	/// save doesn't write over it: the player's file is set aside, whole.
	#[test]
	fn a_file_that_cant_be_read_is_set_aside_not_written_over() {
		let dir = test_dir("unreadable");
		let path = dir.join(FILE_NAME);
		let ansi = b"install.data_dir = D:\\Spiele\\Br\xFCder\\data\nsaves.dir = D:\\saves\n";
		std::fs::write(&path, ansi).expect("write");
		let mut settings = Settings::load(Some(path.clone()));
		let told = settings.unreadable().expect("the player is told");
		assert!(told.contains(&path.display().to_string()) && told.contains("line 1 isn't UTF-8"), "{told}");
		assert!(told.contains("settings.cfg.unreadable"), "{told}");
		assert_eq!(settings.chosen_data_dir(), None);
		settings.keep_ignored_update("0.3.0").expect("save");
		let aside = dir.join("settings.cfg.unreadable");
		assert_eq!(std::fs::read(&aside).expect("the player's file"), ansi);
		assert_eq!(std::fs::read_to_string(&path).expect("bb's"), "update.ignored_version = 0.3.0\n");
		assert_eq!(settings.unreadable(), None, "told once");
		// Again: the first one set aside stays.
		std::fs::write(&path, b"\xFF\xFF").expect("write");
		settings.keep_ignored_update("0.4.0").expect("save");
		assert_eq!(std::fs::read(&aside).expect("the first"), ansi);
		assert_eq!(std::fs::read(dir.join("settings.cfg.unreadable-2")).expect("the second"), b"\xFF\xFF");
		assert_eq!(Settings::load(Some(path)).ignored_update(), Some("0.4.0"));
		let _ = std::fs::remove_dir_all(dir);
	}

	/// A settings file of another name (`--settings`), with one set aside before still
	/// there: the player is told the name it will be kept under, and it is.
	#[test]
	fn the_player_is_told_the_name_the_file_is_set_aside_under() {
		let dir = test_dir("unreadable_named");
		let path = dir.join("other.cfg");
		std::fs::write(&path, b"\xFF\xFF").expect("write");
		std::fs::write(dir.join("other.cfg.unreadable"), b"before").expect("write");
		let mut settings = Settings::load(Some(path.clone()));
		let told = settings.unreadable().expect("the player is told");
		assert!(told.ends_with("kept beside the new one as other.cfg.unreadable-2."), "{told}");
		settings.keep_ignored_update("0.3.0").expect("save");
		assert_eq!(std::fs::read(dir.join("other.cfg.unreadable-2")).expect("set aside"), b"\xFF\xFF");
		assert_eq!(std::fs::read(dir.join("other.cfg.unreadable")).expect("the one before"), b"before");
		let _ = std::fs::remove_dir_all(dir);
	}

	/// A save leaves the settings file and nothing else, and goes through a link to
	/// the file it names.
	#[test]
	fn a_save_replaces_the_file_whole() {
		let dir = test_dir("whole");
		let path = dir.join(FILE_NAME);
		let mut settings = Settings::load(Some(path.clone()));
		settings.keep_ignored_update("0.3.0").expect("save");
		settings.keep_ignored_update("0.4.0").expect("save");
		let names: Vec<_> = std::fs::read_dir(&dir).expect("dir").map(|e| e.unwrap().file_name()).collect();
		assert_eq!(names, [FILE_NAME], "no file left from the writing");
		assert_eq!(std::fs::read_to_string(&path).expect("the file"), "update.ignored_version = 0.4.0\n");
		#[cfg(unix)]
		{
			let link = dir.join("link.cfg");
			std::os::unix::fs::symlink(&path, &link).expect("link");
			let mut linked = Settings::load(Some(link.clone()));
			linked.keep_ignored_update("0.5.0").expect("save");
			assert!(std::fs::symlink_metadata(&link).expect("the link").file_type().is_symlink(), "still a link");
			assert_eq!(Settings::load(Some(path)).ignored_update(), Some("0.5.0"));
		}
		let _ = std::fs::remove_dir_all(dir);
	}
}
