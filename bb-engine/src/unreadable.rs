//! A file an archive lists but doesn't give: what the player is told, naming the file
//! and its archive, so a damaged mod can be found and downloaded again.

use std::path::Path;

/// Why an archive's entry doesn't read. The archive's index doesn't say which: a failed
/// read is a CRC that doesn't match, data that ends early or goes on past its declared
/// size or past what any game file holds (a deflate bomb), encryption, or a compression
/// other than the two this build reads.
pub(crate) const REASON: &str = "the file is damaged, or packed in a way the game can't read (only stored and deflated files are read)";

/// The entry `path` of `archive`, as messages name it.
pub(crate) fn file(path: &str, archive: &Path) -> String {
	format!("\"{path}\" in \"{}\"", archive.display())
}
