//! `coui://` resources: the files the UI loads, served from the game's archives.
//!
//! The UI addresses everything as `coui://<path>`, where `<path>` is an archive path:
//! `coui://ui/main.html`, `coui://gfx/ui/...png`, `coui://gfx/fonts/...ttf`. A few
//! vanilla references point at loose files beside the archives instead
//! (`coui://data/gfx/fonts/cinzel/...`, relative to the game directory in the original).
//!
//! Lookup order (probed 2026-10-13): the archives, last-loaded first (so a mod archive
//! shadows vanilla), with exact casing (`coui://ui/MAIN.html` fails in the original);
//! the last archive that has the file gives it, and a copy there that doesn't read is
//! not replaced by an earlier one (ours, as for the game's other files: what the
//! original does isn't probed); then loose files on disk, case-insensitively as on Windows. The original looks below
//! the install folder; we read only the data folder (user, 2026-11-01), so
//! `coui://data/<path>` and `coui://<path>` are both the data folder's `<path>`. A query
//! (`?reload=…`) is ignored. (Chromium lowercases the first segment, the URL host; no
//! UI file uses an uppercase one.)
//!
//! [`UiFiles`] is `Send + Sync`: the browser serves `coui://` requests on its own
//! threads, never waiting on the game thread.

use std::io;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use bb_engine::DatArchive;

/// The URL scheme the UI uses.
pub const SCHEME: &str = "coui";

/// The UI's entry page.
pub const MAIN_PAGE: &str = "coui://ui/main.html";

/// The UI's file system: archives in load order, plus the data folder's loose files.
pub struct UiFiles {
	/// The archives' files, in load order.
	paths: Vec<PathBuf>,
	archives: Mutex<Vec<DatArchive>>,
	/// The game's data folder (`coui://data/...` and other loose files resolve below
	/// it), if known.
	data_dir: Option<PathBuf>,
}

impl UiFiles {
	/// Open `archives` (mounted in load order: a later one overrides an earlier one).
	/// Loose files are looked up below `data_dir`, the game's data folder.
	pub fn open(archives: &[PathBuf], data_dir: Option<PathBuf>) -> io::Result<Self> {
		let mut archives = archives.to_vec();
		bb_engine::load_order::sort(&mut archives);
		Ok(UiFiles {
			archives: Mutex::new(open_all(&archives)?),
			paths: archives,
			data_dir,
		})
	}

	/// The archives' files, in load order (to watch them for changes).
	pub fn archive_paths(&self) -> &[PathBuf] {
		&self.paths
	}

	/// Open the archives again, e.g. after a mod author rebuilt theirs. On an error the
	/// old ones stay.
	pub fn reopen(&self) -> io::Result<()> {
		let reopened = open_all(&self.paths)?;
		*self.archives.lock().unwrap_or_else(|e| e.into_inner()) = reopened;
		Ok(())
	}

	/// Open an install's `data_*.dat` archives (`data_dir` is the game's `data/`).
	/// With `mods`, its mods too (every `.zip`, see [`bb_engine::harness::mod_archives`]),
	/// all in the original's load order ([`bb_engine::load_order`]).
	pub fn open_install(data_dir: &Path, mods: bool) -> io::Result<Self> {
		let mut archives = bb_engine::harness::data_archives(data_dir)?;
		if mods {
			archives.extend(bb_engine::harness::mod_archives(data_dir)?);
		}
		Self::open(&archives, Some(data_dir.to_path_buf()))
	}

	/// The bytes of `path` (an archive path such as `ui/main.html`), or `None`.
	///
	/// The archives and the loose files see one path ([`normalise`]): `ui\main.html`
	/// (a page's `%5C`) is the archive entry `ui/main.html` as it is the loose file, so
	/// the last archive's copy wins over a loose one either way, and a name refused for
	/// a loose file is refused for an archive entry too.
	pub fn read(&self, path: &str) -> Option<Vec<u8>> {
		let path = normalise(path)?;
		{
			let mut archives = self.archives.lock().unwrap_or_else(|e| e.into_inner());
			// The last archive's copy is the file, as for the game's other files: one
			// that doesn't read (logged) isn't replaced by an earlier archive's or a
			// loose one.
			if let Some(archive) = archives.iter_mut().rev().find(|archive| archive.contains(&path)) {
				return archive.read_or_report(&path);
			}
		}
		self.read_loose(&path)
	}

	/// A loose file in the data folder, matching each segment case-insensitively if the
	/// exact name is missing. `data/<path>` is the data folder's `<path>` (vanilla's UI
	/// loads its Cinzel fonts as `coui://data/gfx/fonts/...`: in the original, through the
	/// install folder, which we don't read). Never leaves the data folder: the path is
	/// taken apart into plain names first ([`loose_names`]), whatever the page escaped
	/// in its URL (`%5C`, `%3A`).
	fn read_loose(&self, path: &str) -> Option<Vec<u8>> {
		let mut current = self.data_dir.clone()?;
		for segment in loose_names(path)? {
			let exact = current.join(segment);
			current = if exact.exists() {
				exact
			} else {
				std::fs::read_dir(&current)
					.ok()?
					.flatten()
					.find(|e| {
						e.file_name()
							.to_string_lossy()
							.eq_ignore_ascii_case(segment)
					})?
					.path()
			};
		}
		std::fs::read(current).ok()
	}
}

/// `path` as the archives and the loose files look it up: either slash separates (the
/// original's URL parser turns a `\` into `/`, and it opens loose files as Windows
/// paths), leading slashes are dropped and every name must be a [`plain_name`]; `None`
/// for a path that isn't one. The original reads a `%5C` as a name's character for XHR
/// and decodes it for images; we take it as a slash for both.
fn normalise(path: &str) -> Option<String> {
	let path = path.replace('\\', "/");
	let path = path.trim_start_matches('/');
	(!path.is_empty() && path.split('/').all(plain_name)).then(|| path.to_string())
}

/// The names a loose file's `path` goes through below the data folder, or `None` if it
/// isn't a path below it. Either slash separates (the original opens these as Windows
/// paths), a leading `data` is the data folder itself, and every name must be a
/// [`plain_name`]. The same on every system, whatever its own paths allow.
fn loose_names(path: &str) -> Option<Vec<&str>> {
	let mut names: Vec<&str> = path.split(['/', '\\']).collect();
	if names.len() > 1 && names[0] == "data" {
		names.remove(0);
	}
	names.iter().all(|name| plain_name(name)).then_some(names)
}

/// Whether `name` names one file or folder below the folder it is looked up in, on
/// every system: not empty, no separator, no `:` (a Windows drive or stream: joining
/// `C:\x` to a path replaces the path there), no NUL, not `.` or `..` nor anything else
/// ending in a dot or a space (Windows drops those, so `.. ` is `..`), and not one of
/// Windows' devices (`CON`, `NUL.txt`, `COM1`: reading one reads the device).
fn plain_name(name: &str) -> bool {
	!name.is_empty()
		&& !name.contains(['/', '\\', ':', '\0'])
		&& !name.ends_with(['.', ' '])
		&& !squirrel_bb::file_names::is_windows_device(name)
}

/// Open the archives, following a mod a probe has moved since it was listed (see
/// [`bb_engine::harness::locate_mod`]).
fn open_all(paths: &[PathBuf]) -> io::Result<Vec<DatArchive>> {
	paths.iter().map(|p| DatArchive::open(bb_engine::harness::locate_mod(p))).collect()
}

/// The archive path a `coui://` URL names: scheme, query and fragment stripped,
/// percent-escapes decoded and `.`/`..` segments resolved. `None` for another scheme.
pub fn url_to_path(url: &str) -> Option<String> {
	let rest = url
		.strip_prefix("coui://")
		.or_else(|| url.strip_prefix("coui:"))?;
	let rest = rest.split(['?', '#']).next().unwrap_or("");
	let decoded = percent_decode(rest);
	let mut segments: Vec<&str> = Vec::new();
	for segment in decoded.split('/') {
		match segment {
			"" | "." => {}
			".." => {
				segments.pop();
			}
			s => segments.push(s),
		}
	}
	Some(segments.join("/"))
}

fn percent_decode(text: &str) -> String {
	let bytes = text.as_bytes();
	let mut out = Vec::with_capacity(bytes.len());
	let mut i = 0;
	let hex = |b: u8| (b as char).to_digit(16).map(|d| d as u8);
	while i < bytes.len() {
		if bytes[i] == b'%'
			&& i + 2 < bytes.len()
			&& let (Some(high), Some(low)) = (hex(bytes[i + 1]), hex(bytes[i + 2]))
		{
			out.push(high << 4 | low);
			i += 3;
			continue;
		}
		out.push(bytes[i]);
		i += 1;
	}
	String::from_utf8_lossy(&out).into_owned()
}

/// The MIME type for a path, by extension.
pub fn mime_type(path: &str) -> &'static str {
	let ext = path.rsplit('.').next().unwrap_or("").to_ascii_lowercase();
	match ext.as_str() {
		"html" | "htm" => "text/html",
		// `.mjs`: ES modules from mods that opt into modern tooling.
		"js" | "mjs" => "text/javascript",
		"css" => "text/css",
		// `.map`: source maps, which DevTools fetches for bundled mod code.
		"json" | "map" => "application/json",
		"png" => "image/png",
		"jpg" | "jpeg" => "image/jpeg",
		"gif" => "image/gif",
		"svg" => "image/svg+xml",
		"webp" => "image/webp",
		"ttf" => "font/ttf",
		"otf" => "font/otf",
		"woff" => "font/woff",
		"woff2" => "font/woff2",
		"ogg" => "audio/ogg",
		"wav" => "audio/wav",
		"mp3" => "audio/mpeg",
		"txt" => "text/plain",
		_ => "application/octet-stream",
	}
}

#[cfg(test)]
mod tests {
	use super::{mime_type, url_to_path};

	#[test]
	fn urls_map_to_archive_paths() {
		assert_eq!(
			url_to_path("coui://ui/main.html").as_deref(),
			Some("ui/main.html")
		);
		assert_eq!(
			url_to_path("coui://ui/screens/../globals.css?v=2#x").as_deref(),
			Some("ui/globals.css")
		);
		assert_eq!(
			url_to_path("coui://gfx/ui/a%20b.png").as_deref(),
			Some("gfx/ui/a b.png")
		);
		assert_eq!(url_to_path("https://example.com/"), None);
	}

	#[test]
	fn loose_files_come_from_the_data_folder_only() {
		let game = std::env::temp_dir().join(format!("bb-coui-loose-{}", std::process::id()));
		std::fs::create_dir_all(game.join("data/gfx/fonts")).unwrap();
		std::fs::write(game.join("data/gfx/fonts/Cinzel.ttf"), b"font").unwrap();
		std::fs::write(game.join("outside.txt"), b"install folder").unwrap();
		let files = super::UiFiles::open(&[], Some(game.join("data"))).unwrap();
		assert_eq!(files.read("data/gfx/fonts/Cinzel.ttf").as_deref(), Some(&b"font"[..]));
		assert_eq!(files.read("gfx/fonts/cinzel.ttf").as_deref(), Some(&b"font"[..]), "case-insensitive");
		assert_eq!(files.read("outside.txt"), None, "the install folder isn't read");
		assert_eq!(files.read("data/../outside.txt"), None);
		std::fs::remove_dir_all(game).unwrap();
	}

	/// What a page can ask for with escapes (`%5C` is `\`, `%3A` is `:`): on Windows a
	/// name holding a separator or a drive would walk out of the data folder, so no
	/// system takes one.
	#[test]
	fn loose_paths_hold_plain_names_only() {
		let names = |url: &str| super::loose_names(&url_to_path(url).unwrap()).map(|n| n.join("|"));
		for url in [
			"coui://data/C:%5CUsers%5CPublic%5Cdesktop.ini",
			"coui://data/C%3A/Users/Public/desktop.ini",
			"coui://data/..%5C..%5C..%5Csteam_appid.txt",
			"coui://data/gfx/..%5C..%5Coutside.txt",
			"coui://data/%5C%5Cserver%5Cshare%5Cfile.txt",
			"coui://data/%5CWindows%5Cwin.ini",
			"coui://data/gfx/a%00b.png",
			"coui://data/gfx/file.txt::$DATA",
			"coui://data/gfx/..%20/outside.txt",
			"coui://data/gfx/.../outside.txt",
			"coui://data/gfx/con",
			"coui://data/gfx/NUL.txt",
			"coui://data/gfx/Com1.png",
			"coui://data/gfx/COM%C2%B9",
			"coui://data/gfx/lpt%C2%B3.txt",
		] {
			assert_eq!(names(url), None, "{url}");
		}
		assert_eq!(names("coui://data/gfx/fonts/Cinzel.ttf").as_deref(), Some("gfx|fonts|Cinzel.ttf"));
		assert_eq!(names("coui://gfx/fonts/Cinzel.ttf").as_deref(), Some("gfx|fonts|Cinzel.ttf"));
		// Either slash separates, as in the original's Windows paths.
		assert_eq!(names("coui://data/gfx%5Cfonts%5CCinzel.ttf").as_deref(), Some("gfx|fonts|Cinzel.ttf"));
		// Names that only look like those.
		assert_eq!(names("coui://data/gfx/console.png").as_deref(), Some("gfx|console.png"));
		assert_eq!(names("coui://data/gfx/a..b.png").as_deref(), Some("gfx|a..b.png"));
		assert_eq!(names("coui://data/gfx/COM10.png").as_deref(), Some("gfx|COM10.png"));
		assert_eq!(names("coui://data/gfx/COM%C2%B9%C2%B9").as_deref(), Some("gfx|COM¹¹"));
	}

	/// The same through the file system, where this system's can show it: either slash
	/// separates, and a name with a drive or a separator in it is refused, even one that
	/// exists (here a file may be named `C:\secret.txt`).
	#[test]
	fn loose_files_are_found_by_plain_names_only() {
		let game = std::env::temp_dir().join(format!("bb-coui-names-{}", std::process::id()));
		std::fs::create_dir_all(game.join("data/gfx/fonts")).unwrap();
		std::fs::write(game.join("data/gfx/fonts/Cinzel.ttf"), b"font").unwrap();
		std::fs::write(game.join("outside.txt"), b"install folder").unwrap();
		let files = super::UiFiles::open(&[], Some(game.join("data"))).unwrap();
		assert_eq!(files.read("data/..\\outside.txt"), None);
		assert_eq!(files.read("data/gfx\\..\\..\\outside.txt"), None);
		#[cfg(unix)]
		{
			std::fs::write(game.join("data/C:\\secret.txt"), b"secret").unwrap();
			std::fs::write(game.join("data/gfx/..\\..\\outside.txt"), b"secret").unwrap();
			assert_eq!(files.read("data/C:\\secret.txt"), None, "a drive");
			assert_eq!(files.read("data/gfx/..\\..\\outside.txt"), None, "a separator in a name");
		}
		assert_eq!(files.read("data\\gfx\\FONTS/cinzel.ttf").as_deref(), Some(&b"font"[..]), "mixed slashes");
		std::fs::remove_dir_all(game).unwrap();
	}

	/// A zip of stored `entries` (name, compression method, data), CRC 0: an empty entry
	/// stored reads, any other doesn't.
	fn zip(path: &std::path::Path, entries: &[(&str, u16, &[u8])]) {
		let (mut out, mut dir) = (Vec::new(), Vec::new());
		for &(name, method, data) in entries {
			let at = out.len() as u32;
			let common = |out: &mut Vec<u8>| {
				for v in [20u16, 0, method, 0, 0x21] {
					out.extend_from_slice(&v.to_le_bytes());
				}
				for v in [0u32, data.len() as u32, data.len() as u32] {
					out.extend_from_slice(&v.to_le_bytes());
				}
				out.extend_from_slice(&(name.len() as u16).to_le_bytes());
			};
			out.extend_from_slice(&0x0403_4b50u32.to_le_bytes());
			common(&mut out);
			out.extend_from_slice(&0u16.to_le_bytes());
			out.extend_from_slice(name.as_bytes());
			out.extend_from_slice(data);
			dir.extend_from_slice(&0x0201_4b50u32.to_le_bytes());
			dir.extend_from_slice(&20u16.to_le_bytes());
			common(&mut dir);
			dir.extend_from_slice(&[0; 12]);
			dir.extend_from_slice(&at.to_le_bytes());
			dir.extend_from_slice(name.as_bytes());
		}
		let dir_at = out.len() as u32;
		out.extend_from_slice(&dir);
		out.extend_from_slice(&0x0605_4b50u32.to_le_bytes());
		out.extend_from_slice(&[0; 4]);
		for _ in 0..2 {
			out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
		}
		out.extend_from_slice(&(dir.len() as u32).to_le_bytes());
		out.extend_from_slice(&dir_at.to_le_bytes());
		out.extend_from_slice(&0u16.to_le_bytes());
		std::fs::write(path, out).unwrap();
	}

	#[test]
	fn a_mods_file_that_doesnt_read_is_not_replaced_by_an_earlier_copy() {
		let game = std::env::temp_dir().join(format!("bb-coui-unreadable-{}", std::process::id()));
		std::fs::create_dir_all(game.join("data/ui")).unwrap();
		std::fs::write(game.join("data/ui/both.js"), b"loose").unwrap();
		std::fs::write(game.join("data/ui/loose.js"), b"loose").unwrap();
		let (vanilla, modded) = (game.join("data/data_001.dat"), game.join("data/mod_a.zip"));
		zip(&vanilla, &[("ui/both.js", 0, b""), ("ui/vanilla.js", 0, b"")]);
		// Method 12 (bzip2): listed, and not read by this build.
		zip(&modded, &[("ui/both.js", 12, b"the mod's")]);
		let files = super::UiFiles::open(&[vanilla, modded], Some(game.join("data"))).unwrap();
		assert_eq!(files.read("ui/both.js"), None, "the mod's copy is the file");
		assert_eq!(files.read("ui/vanilla.js").as_deref(), Some(&b""[..]));
		assert_eq!(files.read("ui/loose.js").as_deref(), Some(&b"loose"[..]), "no archive has it");
		std::fs::remove_dir_all(game).unwrap();
	}

	/// A path with `\\` in it (a page's `%5C`) is the same file in an archive as on
	/// disk: the archive's copy wins over a loose one, and a refused name is refused for
	/// both.
	#[test]
	fn backslashes_name_the_same_file_in_archives_and_on_disk() {
		let game = std::env::temp_dir().join(format!("bb-coui-backslash-{}", std::process::id()));
		std::fs::create_dir_all(game.join("data/ui")).unwrap();
		std::fs::write(game.join("data/ui/both.js"), b"loose").unwrap();
		std::fs::write(game.join("data/ui/loose.js"), b"loose").unwrap();
		// On Windows `nul.js` is the NUL device: no file can have that name there.
		#[cfg(not(windows))]
		std::fs::write(game.join("data/ui/nul.js"), b"loose").unwrap();
		let archive = game.join("data/data_001.dat");
		zip(&archive, &[("ui/both.js", 0, b""), ("ui/nul.js", 0, b"")]);
		let files = super::UiFiles::open(&[archive], Some(game.join("data"))).unwrap();
		for url in ["coui://ui/both.js", "coui://ui%5Cboth.js", "coui://%5Cui%5Cboth.js"] {
			let path = url_to_path(url).unwrap();
			assert_eq!(files.read(&path).as_deref(), Some(&b""[..]), "{url}: the archive's copy");
		}
		for url in ["coui://ui/loose.js", "coui://ui%5Cloose.js", "coui://data%5Cui%5Cloose.js"] {
			let path = url_to_path(url).unwrap();
			assert_eq!(files.read(&path).as_deref(), Some(&b"loose"[..]), "{url}: no archive has it");
		}
		for url in ["coui://ui/nul.js", "coui://ui%5Cnul.js", "coui://ui/both.js%5C", "coui://ui%5C..%5Cui/both.js"] {
			let path = url_to_path(url).unwrap();
			assert_eq!(files.read(&path), None, "{url}: refused in the archive and on disk");
		}
		std::fs::remove_dir_all(game).unwrap();
	}

	#[test]
	fn mime_types_by_extension() {
		assert_eq!(mime_type("ui/main.html"), "text/html");
		assert_eq!(mime_type("gfx/fonts/x.TTF"), "font/ttf");
		assert_eq!(mime_type("ui/mods/x/app.mjs"), "text/javascript");
		assert_eq!(mime_type("ui/mods/x/app.js.map"), "application/json");
	}
}
