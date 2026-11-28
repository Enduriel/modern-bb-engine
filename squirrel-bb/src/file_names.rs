//! File names that are the same on every system: what a name a script or a page hands
//! the engine may not be, whatever this system's own paths allow, so a save or a
//! mod's file behaves the same on Windows as on Linux and macOS.

/// Whether `name` (one name in a path, no separator) is one of Windows' devices: `CON`,
/// `PRN`, `AUX`, `NUL`, `CONIN$`, `CONOUT$`, `COM1` to `COM9` and `LPT1` to `LPT9`, and
/// `COM¹` to `COM³` and `LPT¹` to `LPT³`, in any case, with any extension (`NUL.txt`,
/// `com1.sav`) and spaces before it. Opening one opens the device (Windows 11 still
/// reads `NUL`, `CON` and the rest without an extension as devices, earlier ones with
/// any).
pub fn is_windows_device(name: &str) -> bool {
	const DEVICES: [&str; 6] = ["CON", "PRN", "AUX", "NUL", "CONIN$", "CONOUT$"];
	let stem = name.split('.').next().unwrap_or_default().trim_end_matches(' ');
	// `COM1`, and `COM¹` to `COM³`, which Windows takes as devices too.
	let numbered = |prefix: &str| {
		let digit = stem.get(..3).filter(|start| start.eq_ignore_ascii_case(prefix)).map(|_| &stem[3..]);
		digit.is_some_and(|digit| {
			let mut chars = digit.chars();
			chars.next().is_some_and(|c| c.is_ascii_digit() || matches!(c, '¹' | '²' | '³')) && chars.next().is_none()
		})
	};
	DEVICES.iter().any(|device| stem.eq_ignore_ascii_case(device)) || numbered("COM") || numbered("LPT")
}

#[cfg(test)]
mod tests {
	use super::is_windows_device;

	#[test]
	fn devices_in_any_case_with_any_extension() {
		for name in ["CON", "con", "Nul.txt", "AUX.sav", "prn", "CONIN$", "conout$.x", "COM1", "com9.sav", "LPT1", "COM¹", "lpt³.txt", "NUL .txt"] {
			assert!(is_windows_device(name), "{name}");
		}
		for name in ["console", "a.con", "COM10", "COM", "LPT0x", "COM¹¹", "nul_save", "autosave", "bb_probe_con"] {
			assert!(!is_windows_device(name), "{name}");
		}
	}
}
