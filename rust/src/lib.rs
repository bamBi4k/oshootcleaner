//! Platform-independent processing primitives for OhShootCleaner.
//! Android framework access remains in the Kotlin host.

#[cfg(target_os = "android")]
mod analysis_snapshot_jni;
#[cfg(target_os = "android")]
mod android_jni;

pub mod analysis;
pub mod analysis_data_snapshot;
pub mod analysis_data_snapshot_registry;
pub mod analysis_deletion;
pub mod analysis_list_projection;
pub mod analysis_pipeline;
pub mod analysis_presentation;
pub mod analysis_run;
pub mod analysis_run_sessions;
pub mod analysis_snapshot;
pub mod applications;
pub mod battery;
pub mod battery_trend;
pub mod duplicate_verification;
pub mod duplicates;
pub mod foreign_cache;
pub mod formatting;
pub mod hashing;
pub mod jni_contract;
pub mod native_sessions;
pub mod network;
#[cfg(unix)]
pub mod owned_fd;
pub mod safety;
pub mod scan_items;
pub mod scan_lifecycle;
pub mod sorting;
pub mod storage;
pub mod storage_breakdown;
pub mod storage_scan;
pub mod unused_apps;
pub mod verification;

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
        if read == 0 {
            break;
        }
        total = total
            .checked_add(read as u64)
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "stream length overflow"))?;
        if total > expected_size {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "stream exceeds expected size",
            ));
        }
        hasher.update(&buffer[..read]);
    }
    if total != expected_size {
        return Err(io::Error::new(
            io::ErrorKind::UnexpectedEof,
            "stream shorter than expected size",
        ));
    }
    Ok(hex_digest(hasher.finalize().into()))
}

/// Matches the Kotlin candidate fingerprint: full small-file hash, or head +
/// 0x01 separator + tail for larger files. Large matches still need full SHA-256.
pub fn content_fingerprint<R: Read + Seek>(
    reader: &mut R,
    expected_size: u64,
) -> io::Result<String> {
    if expected_size < MIN_DUPLICATE_SIZE {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "file below duplicate minimum",
        ));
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    #[test]
    fn known_sha256_vectors() {
        assert_eq!(
            full_sha256(&mut Cursor::new(Vec::<u8>::new()), 0).unwrap(),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        assert_eq!(
            full_sha256(&mut Cursor::new(b"abc".to_vec()), 3).unwrap(),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }

    #[test]
    fn rejects_short_and_long_streams() {
        assert_eq!(
            full_sha256(&mut Cursor::new(b"ab"), 3).unwrap_err().kind(),
            io::ErrorKind::UnexpectedEof
        );
        assert_eq!(
            full_sha256(&mut Cursor::new(b"abcd"), 3)
                .unwrap_err()
                .kind(),
            io::ErrorKind::InvalidData
        );
    }

    #[test]
    fn small_fingerprint_is_exact_hash() {
        let bytes = vec![7u8; 4096];
        let expected = full_sha256(&mut Cursor::new(bytes.clone()), bytes.len() as u64).unwrap();
        assert_eq!(
            content_fingerprint(&mut Cursor::new(bytes.clone()), bytes.len() as u64).unwrap(),
            expected
        );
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
}
