//! The seam between the module system and wherever script bytes come from.

/// What a [`ScriptSource`] hands back for a path: either Squirrel source text to
/// compile, or a closure already serialized in *this VM's* bytecode format (e.g.
/// a transcoded game `.cnut`) to load directly.
pub enum LoadedScript {
	/// Squirrel source text — compiled and run.
	Source(Vec<u8>),
	/// Bytecode in this VM's `sq_writeclosure` format — loaded via
	/// `SQVM::load_closure` and run. (The source is responsible for decrypting +
	/// transcoding a game `.cnut` to this VM's format before returning it.)
	Bytecode(Vec<u8>),
}

/// A script's file that is there but can't be loaded (see
/// [`ScriptSource::load_failure`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoadFailure {
	/// The file, as a player finds it: its path, and the archive it is in.
	pub file: String,
	/// Why it can't be loaded.
	pub reason: String,
}

/// Resolves a script path (no extension, e.g. `scripts/entity/tactical/actor`) to
/// its contents.
///
/// This is where the VFS / file-replacement layer plugs in: the module system
/// calls [`load`](ScriptSource::load) whenever it must bring a script in, and the
/// higher-level host decides which mod or vanilla file actually answers (per the
/// BB "replacing files" rules — notably, a mod's `.nut` source overrides a vanilla
/// `.cnut`). Keeping it a trait keeps the VFS out of this crate.
///
/// Paths are passed already normalized (forward slashes, no extension), so an
/// implementation can key its storage on the path verbatim.
pub trait ScriptSource {
	/// Return the script at `path` (as source or bytecode), or `None` if no file
	/// provides it.
	fn load(&self, path: &str) -> Option<LoadedScript>;

	/// Why [`load`](Self::load) gave `None` for `path` although a file provides the
	/// script: the file can't be read, or isn't code this engine can take. `None` when no
	/// file provides it (the default: a source whose files always load).
	fn load_failure(&self, path: &str) -> Option<LoadFailure> {
		let _ = path;
		None
	}

	/// List every file under `prefix`, **recursively**, as extension-less paths (a
	/// script's is its `load`-able path) in deterministic (lexicographic) order — or
	/// `None` if `prefix` names no directory. The original lists every file, not just
	/// scripts (mods find their JS under `ui/mods/` this way).
	///
	/// This backs `IO.enumerateFiles`, which `preload.nut` calls to sweep
	/// `scripts/config/`, `scripts/dlc/`, and `scripts/`. The `None` return is
	/// meaningful: the DLC sweep is guarded against it, so a missing `scripts/dlc/`
	/// must return `None` (not an empty array). `prefix` may or may not end in `/`;
	/// it is matched at a path-segment boundary either way.
	///
	/// Implementations must:
	/// - return paths in the same extension-less, forward-slash form `load` takes
	///   (strip the file name's extension), recursing into subdirectories;
	/// - **never panic** — this is reached through the native trampoline (an
	///   `extern "C"` boundary where unwinding is UB), so a filesystem error must
	///   become `None`/empty, not an `unwrap`.
	fn list_prefix(&self, prefix: &str) -> Option<Vec<String>>;

	/// The bytes of a non-script game file at `path` (with its extension, e.g.
	/// `gfx/masks/hex_mask.0`), resolved like scripts (a mod's copy wins), or `None`
	/// if no file provides it. Engine natives read data the game ships through this
	/// (the tile-picking masks). Must never panic, like [`list_prefix`](Self::list_prefix).
	fn read_file(&self, _path: &str) -> Option<Vec<u8>> {
		None
	}

	/// Whether this source keeps compiled scripts (see [`load_for`](Self::load_for) and
	/// [`compiled`](Self::compiled)). When `false` (the default), the module system skips
	/// fingerprinting and serializing compiles.
	fn caches_compiles(&self) -> bool {
		false
	}

	/// [`load`](Self::load) for a VM whose compile context (its constant table and
	/// debug-info flag, which change what a compile produces) fingerprints to
	/// `context()`. A source with a compile cache may answer a script it would return as
	/// source with the bytecode an identical earlier compile produced. `context` is only
	/// computed if called.
	fn load_for(&self, path: &str, context: &dyn Fn() -> u64) -> Option<LoadedScript> {
		let _ = context;
		self.load(path)
	}

	/// `path`, returned as source, compiled to `bytecode` in compile context `context`,
	/// and the compile left that context unchanged (it declared no constants). A source
	/// with a compile cache may keep it for [`load_for`](Self::load_for).
	fn compiled(&self, path: &str, context: u64, bytecode: &[u8]) {
		let _ = (path, context, bytecode);
	}
}
