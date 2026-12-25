//! Platform-independent CF_UNICODETEXT parsing with explicit bounds.
//!
//! The Windows clipboard reader obtains the allocated HGLOBAL size first and
//! passes a byte slice of exactly that size here. The parser never reads past
//! the slice, requires a UTF-16 NUL terminator inside the bound and applies a
//! maximum size limit.

use crate::PlatformError;

/// Maximum accepted clipboard text size in bytes (UTF-16 inclusive of the
/// terminator).
pub const MAX_CLIPBOARD_BYTES: usize = 4 * 1024 * 1024;

/// Parse a bounded little-endian UTF-16 block. Returns `Ok(None)` for a block
/// that starts with a NUL (empty clipboard text).
pub fn parse_utf16_block(bytes: &[u8]) -> Result<Option<String>, PlatformError> {
    if bytes.len() > MAX_CLIPBOARD_BYTES {
        return Err(PlatformError::Other(format!(
            "clipboard text is too large ({} bytes, limit {MAX_CLIPBOARD_BYTES})",
            bytes.len()
        )));
    }
    if bytes.is_empty() {
        return Err(PlatformError::Other(
            "clipboard block is empty or has an odd size".into(),
        ));
    }
    if !bytes.len().is_multiple_of(2) {
        return Err(PlatformError::Other(
            "clipboard block has an odd byte length".into(),
        ));
    }
    let units: Vec<u16> = bytes
        .as_chunks::<2>()
        .0
        .iter()
        .map(|c| u16::from_le_bytes([c[0], c[1]]))
        .collect();
    let Some(end) = units.iter().position(|&u| u == 0) else {
        return Err(PlatformError::Other(
            "clipboard text has no NUL terminator inside the allocated block".into(),
        ));
    };
    if end == 0 {
        return Ok(None);
    }
    Ok(Some(String::from_utf16_lossy(&units[..end])))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn enc(text: &str, terminator: bool) -> Vec<u8> {
        let mut v: Vec<u16> = text.encode_utf16().collect();
        if terminator {
            v.push(0);
        }
        v.iter().flat_map(|u| u.to_le_bytes()).collect()
    }

    #[test]
    fn normal_persian_and_empty() {
        let b = enc("Hello", true);
        assert_eq!(parse_utf16_block(&b).unwrap().as_deref(), Some("Hello"));
        let b = enc("سلام دنیا", true);
        assert_eq!(parse_utf16_block(&b).unwrap().as_deref(), Some("سلام دنیا"));
        let b = enc("", true);
        assert_eq!(parse_utf16_block(&b).unwrap(), None);
        // Empty allocation is an error, not a panic.
        assert!(parse_utf16_block(&[]).is_err());
        // Odd size is rejected.
        assert!(parse_utf16_block(&[1, 2, 3]).is_err());
    }

    #[test]
    fn invalid_utf16_is_replaced_not_panicking() {
        // Lone high surrogate followed by NUL.
        let units: [u16; 2] = [0xD800, 0];
        let mut b = Vec::new();
        for u in units {
            b.extend_from_slice(&u.to_le_bytes());
        }
        let s = parse_utf16_block(&b).unwrap().unwrap();
        assert!(s.contains('\u{FFFD}'));
    }

    #[test]
    fn unterminated_and_oversized_are_rejected() {
        let b = enc("no terminator", false);
        assert!(parse_utf16_block(&b).is_err());
        // A NUL after the size limit must not be reachable.
        let mut big = vec![b'A'; MAX_CLIPBOARD_BYTES + 2];
        big[0] = b'A';
        big[1] = 0;
        assert!(parse_utf16_block(&big).is_err());
        // Data of exactly the allowed size with terminator is accepted.
        let mut exact = vec![0u8; MAX_CLIPBOARD_BYTES];
        for i in (0..MAX_CLIPBOARD_BYTES - 2).step_by(2) {
            exact[i] = b'a';
        }
        let s = parse_utf16_block(&exact).unwrap().unwrap();
        assert_eq!(s.len(), MAX_CLIPBOARD_BYTES / 2 - 1);
    }
}
