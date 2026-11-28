//! The settings file's bytes as text. bb writes UTF-8, but the player may write the
//! file too (the not-found window tells them to, for the game's folder), with what
//! their system has: Notepad's "UTF-8 with BOM", or Windows PowerShell's `>`, which
//! writes UTF-16 with a byte order mark. Both are read. Anything else that isn't UTF-8
//! (an ANSI code page with a letter beyond ASCII, UTF-16 without its mark) can't be
//! told apart reliably, so it is not guessed at: the file is unreadable, and why.

/// The text of a settings file's `bytes`, or why they aren't text bb reads.
pub fn decode(bytes: &[u8]) -> Result<String, String> {
	let text = match bytes {
		[0xEF, 0xBB, 0xBF, rest @ ..] => utf8(rest)?,
		[0xFF, 0xFE, rest @ ..] => utf16(rest, u16::from_le_bytes)?,
		[0xFE, 0xFF, rest @ ..] => utf16(rest, u16::from_be_bytes)?,
		_ => utf8(bytes)?,
	};
	if text.contains('\0') {
		return Err("it has NUL characters, so it isn't plain text (UTF-16 without a byte order mark?)".to_string());
	}
	Ok(text)
}

fn utf8(bytes: &[u8]) -> Result<String, String> {
	std::str::from_utf8(bytes).map(str::to_string).map_err(|e| {
		let line = bytes[..e.valid_up_to()].iter().filter(|&&b| b == b'\n').count() + 1;
		format!("line {line} isn't UTF-8 text (the file may be in an older encoding, such as ANSI)")
	})
}

fn utf16(bytes: &[u8], unit: fn([u8; 2]) -> u16) -> Result<String, String> {
	let (pairs, rest) = bytes.as_chunks::<2>();
	if !rest.is_empty() {
		return Err("it is UTF-16 cut off in the middle of a character".to_string());
	}
	let units: Vec<u16> = pairs.iter().map(|&pair| unit(pair)).collect();
	String::from_utf16(&units).map_err(|_| "it isn't valid UTF-16 text".to_string())
}

#[cfg(test)]
mod tests {
	use super::decode;

	fn utf16(text: &str, bytes: fn(u16) -> [u8; 2], mark: [u8; 2]) -> Vec<u8> {
		mark.into_iter().chain(text.encode_utf16().flat_map(bytes)).collect()
	}

	#[test]
	fn reads_utf8_with_or_without_its_mark_and_utf16_with_it() {
		let text = "install.data_dir = D:\\Spiele\\Brüder\\data\r\nsaves.dir = E:\\存档\n";
		assert_eq!(decode(text.as_bytes()).as_deref(), Ok(text));
		let marked: Vec<u8> = [0xEF, 0xBB, 0xBF].into_iter().chain(text.bytes()).collect();
		assert_eq!(decode(&marked).as_deref(), Ok(text), "Notepad's UTF-8 with BOM");
		assert_eq!(decode(&utf16(text, u16::to_le_bytes, [0xFF, 0xFE])).as_deref(), Ok(text), "PowerShell's >");
		assert_eq!(decode(&utf16(text, u16::to_be_bytes, [0xFE, 0xFF])).as_deref(), Ok(text));
		assert_eq!(decode(b"").as_deref(), Ok(""));
	}

	#[test]
	fn what_it_cant_read_it_says() {
		// Windows-1252's ü.
		let ansi = b"# mine\ninstall.data_dir = D:\\Spiele\\Br\xFCder\\data\n";
		let why = decode(ansi).unwrap_err();
		assert!(why.contains("line 2 isn't UTF-8"), "{why}");
		let unmarked: Vec<u8> = "a = 1\n".encode_utf16().flat_map(u16::to_le_bytes).collect();
		assert!(decode(&unmarked).unwrap_err().contains("NUL characters"));
		assert!(decode(&[0xFF, 0xFE, b'a']).unwrap_err().contains("cut off"));
		assert!(decode(&[0xFF, 0xFE, 0x00, 0xD8]).unwrap_err().contains("valid UTF-16"), "a lone surrogate");
	}
}
