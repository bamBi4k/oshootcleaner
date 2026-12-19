//! Platform-independent processing primitives for OhShootCleaner.
//! Android framework access remains in the Kotlin host.

use sha2::{Digest, Sha256};
use std::io::{self, Read, Seek, SeekFrom};

pub const FINGERPRINT_BYTES: u64 = 64 * 1024;
pub const IO_BUFFER_BYTES: usize = 128 * 1024;
pub const MIN_DUPLICATE_SIZE: u64 = 64;
pub const FINGERPRINT_FULL_THRESHOLD: u64 = FINGERPRINT_BYTES * 2;

#[inline]
fn hex_digest(digest: [u8; 32]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(64);
    for byte in digest {
        out.push(HEX[(byte >> 4) as usize] as char);
        out.push(HEX[(byte & 0x0f) as usize] as char);
    }
    out
}

/// Hashes exactly expected_size bytes using one reusable 128 KiB buffer.
pub fn full_sha256<R: Read>(reader: &mut R, expected_size: u64) -> io::Result<String> {
    let mut hasher = Sha256::new();
    let mut buffer = [0u8; IO_BUFFER_BYTES];
    let mut total = 0u64;
    loop {
        let read = reader.read(&mut buffer)?;
        if read == 0 { break; }
        total = total.checked_add(read as u64)
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "stream length overflow"))?;
        if total > expected_size {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "stream exceeds expected size"));
        }
        hasher.update(&buffer[..read]);
    }
    if total != expected_size {
        return Err(io::Error::new(io::ErrorKind::UnexpectedEof, "stream shorter than expected size"));
    }
    Ok(hex_digest(hasher.finalize().into()))
}

/// Matches the Kotlin candidate fingerprint: full small-file hash, or head +
/// 0x01 separator + tail for larger files. Large matches still need full SHA-256.
pub fn content_fingerprint<R: Read + Seek>(reader: &mut R, expected_size: u64) -> io::Result<String> {
    if expected_size < MIN_DUPLICATE_SIZE {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "file below duplicate minimum"));
    }
    if expected_size <= FINGERPRINT_FULL_THRESHOLD {
        return full_sha256(reader, expected_size);
    }

    let mut hasher = Sha256::new();
    let mut head = vec![0u8; FINGERPRINT_BYTES as usize];
    reader.read_exact(&mut head)?;
    hasher.update(&head);
    hasher.update([0x01]);
    reader.seek(SeekFrom::Start(expected_size - FINGERPRINT_BYTES))?;
    let mut tail = vec![0u8; FINGERPRINT_BYTES as usize];
    reader.read_exact(&mut tail)?;
    hasher.update(&tail);
    Ok(hex_digest(hasher.finalize().into()))
}

/// Initial localized copy-marker normalization. Full Kotlin regex parity is
/// not claimed until the complete filename corpus has been ported and tested.
pub fn normalize_copy_stem(input: &str) -> String {
    const WORDS: &[&str] = &[
        "copy", "copie", "kopie", "kopia", "kopi", "kopio", "kopya", "copia",
        "cópia", "másolat", "копия", "копія", "副本", "复制", "複製", "コピー",
        "사본", "αντίγραφο", "עותק",
    ];
    let mut value = input.to_lowercase();
    for _ in 0..4 {
        let before = value.clone();
        let trimmed = value.trim_end_matches(|c: char| c.is_whitespace() || "._-".contains(c));
        let mut candidate = trimmed.to_owned();
        if let Some(open) = candidate.rfind(|c| c == '(' || c == '[') {
            let close = if candidate.ends_with(')') { ')' } else { ']' };
            if candidate.ends_with(close) {
                let digits = &candidate[open + 1..candidate.len() - 1];
                if !digits.is_empty() && digits.len() <= 3 && digits.bytes().all(|b| b.is_ascii_digit()) {
                    candidate.truncate(open);
                    candidate = candidate.trim_end_matches(|c: char| c.is_whitespace() || "._-".contains(c)).to_owned();
                }
            }
        }
        for word in WORDS {
            if let Some(prefix) = candidate.strip_prefix(word) {
                let rest = prefix.trim_start_matches(|c: char| c.is_whitespace() || "._-".contains(c));
                if !rest.is_empty() { candidate = rest.to_owned(); break; }
            }
            if let Some(prefix) = candidate.strip_suffix(word) {
                if prefix.ends_with(|c: char| c.is_whitespace() || "._-".contains(c)) {
                    candidate = prefix.trim_end_matches(|c: char| c.is_whitespace() || "._-".contains(c)).to_owned();
                    break;
                }
            }
        }
        value = candidate;
        if value == before { break; }
    }
    if value.trim().is_empty() { input.to_lowercase() } else { value }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    #[test]
    fn known_sha256_vectors() {
        assert_eq!(full_sha256(&mut Cursor::new(Vec::<u8>::new()), 0).unwrap(),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855");
        assert_eq!(full_sha256(&mut Cursor::new(b"abc".to_vec()), 3).unwrap(),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
    }

    #[test]
    fn rejects_short_and_long_streams() {
        assert_eq!(full_sha256(&mut Cursor::new(b"ab"), 3).unwrap_err().kind(), io::ErrorKind::UnexpectedEof);
        assert_eq!(full_sha256(&mut Cursor::new(b"abcd"), 3).unwrap_err().kind(), io::ErrorKind::InvalidData);
    }

    #[test]
    fn small_fingerprint_is_exact_hash() {
        let bytes = vec![7u8; 4096];
        let expected = full_sha256(&mut Cursor::new(bytes.clone()), bytes.len() as u64).unwrap();
        assert_eq!(content_fingerprint(&mut Cursor::new(bytes.clone()), bytes.len() as u64).unwrap(), expected);
    }

    #[test]
    fn large_candidate_fingerprint_ignores_middle_but_full_hash_does_not() {
        let bytes = (0..300_000).map(|i| (i % 251) as u8).collect::<Vec<_>>();
        let mut changed = bytes.clone();
        changed[150_000] ^= 0xff;
        assert_eq!(
            content_fingerprint(&mut Cursor::new(bytes.clone()), bytes.len() as u64).unwrap(),
            content_fingerprint(&mut Cursor::new(changed.clone()), changed.len() as u64).unwrap()
        );
        assert_ne!(
            full_sha256(&mut Cursor::new(bytes.clone()), bytes.len() as u64).unwrap(),
            full_sha256(&mut Cursor::new(changed.clone()), changed.len() as u64).unwrap()
        );
    }

    #[test]
    fn normalizes_common_copy_names() {
        assert_eq!(normalize_copy_stem("holiday copy"), "holiday");
        assert_eq!(normalize_copy_stem("holiday (2)"), "holiday");
        assert_eq!(normalize_copy_stem("copy holiday"), "holiday");
    }
}
