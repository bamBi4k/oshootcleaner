//! Streaming hashes with cooperative cancellation.
//!
//! Cancellation is checked before and after each read. A single blocking read
//! cannot be interrupted by this layer; Android adapters should use bounded
//! content-descriptor reads and close the descriptor when cancellation is requested.

use sha2::{Digest, Sha256};
use std::fmt;
use std::io::{self, Read, Seek, SeekFrom};

use crate::{FINGERPRINT_BYTES, FINGERPRINT_FULL_THRESHOLD, IO_BUFFER_BYTES, MIN_DUPLICATE_SIZE};

#[derive(Debug)]
pub enum HashError {
    Cancelled,
    Io(io::Error),
}

impl fmt::Display for HashError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Cancelled => formatter.write_str("hashing cancelled"),
            Self::Io(error) => write!(formatter, "hashing I/O failed: {error}"),
        }
    }
}

impl std::error::Error for HashError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Cancelled => None,
            Self::Io(error) => Some(error),
        }
    }
}

impl From<io::Error> for HashError {
    fn from(error: io::Error) -> Self {
        Self::Io(error)
    }
}

#[inline]
fn is_cancelled(cancelled: &mut impl FnMut() -> bool) -> Result<(), HashError> {
    if cancelled() {
        Err(HashError::Cancelled)
    } else {
        Ok(())
    }
}

#[inline]
fn hex_digest(digest: [u8; 32]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut output = String::with_capacity(64);
    for byte in digest {
        output.push(HEX[(byte >> 4) as usize] as char);
        output.push(HEX[(byte & 0x0f) as usize] as char);
    }
    output
}

/// Hashes exactly the expected number of bytes, checking cancellation between reads.
pub fn full_sha256_cancellable<R, C>(
    reader: &mut R,
    expected_size: u64,
    mut cancelled: C,
) -> Result<String, HashError>
where
    R: Read,
    C: FnMut() -> bool,
{
    let mut hasher = Sha256::new();
    let mut buffer = [0u8; IO_BUFFER_BYTES];
    let mut total = 0u64;

    loop {
        is_cancelled(&mut cancelled)?;
        let read = reader.read(&mut buffer)?;
        is_cancelled(&mut cancelled)?;
        if read == 0 {
            break;
        }

        total = total
            .checked_add(read as u64)
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "stream length overflow"))?;
        if total > expected_size {
            return Err(HashError::Io(io::Error::new(
                io::ErrorKind::InvalidData,
                "stream exceeds expected size",
            )));
        }
        hasher.update(&buffer[..read]);
    }

    if total != expected_size {
        return Err(HashError::Io(io::Error::new(
            io::ErrorKind::UnexpectedEof,
            "stream shorter than expected size",
        )));
    }

    is_cancelled(&mut cancelled)?;
    Ok(hex_digest(hasher.finalize().into()))
}

fn read_exact_cancellable<R, C>(
    reader: &mut R,
    output: &mut [u8],
    cancelled: &mut C,
) -> Result<(), HashError>
where
    R: Read,
    C: FnMut() -> bool,
{
    let mut filled = 0usize;
    while filled < output.len() {
        is_cancelled(cancelled)?;
        let read = reader.read(&mut output[filled..])?;
        is_cancelled(cancelled)?;
        if read == 0 {
            return Err(HashError::Io(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "stream shorter than expected size",
            )));
        }
        filled += read;
    }
    Ok(())
}

/// Computes the same small-file/full or large-file/head+tail candidate fingerprint,
/// checking cancellation between reads.
pub fn content_fingerprint_cancellable<R, C>(
    reader: &mut R,
    expected_size: u64,
    mut cancelled: C,
) -> Result<String, HashError>
where
    R: Read + Seek,
    C: FnMut() -> bool,
{
    if expected_size < MIN_DUPLICATE_SIZE {
        return Err(HashError::Io(io::Error::new(
            io::ErrorKind::InvalidInput,
            "file below duplicate minimum",
        )));
    }

    if expected_size <= FINGERPRINT_FULL_THRESHOLD {
        return full_sha256_cancellable(reader, expected_size, cancelled);
    }

    let mut hasher = Sha256::new();
    let mut head = vec![0u8; FINGERPRINT_BYTES as usize];
    read_exact_cancellable(reader, &mut head, &mut cancelled)?;
    hasher.update(&head);
    hasher.update([0x01]);

    is_cancelled(&mut cancelled)?;
    let tail_offset = expected_size - FINGERPRINT_BYTES;
    match reader.seek(SeekFrom::Start(tail_offset)) {
        Ok(_) => {}
        Err(error)
            if error.kind() == io::ErrorKind::Unsupported || error.raw_os_error() == Some(29) =>
        {
            // Some Android ContentResolver descriptors are pipe-backed and
            // cannot seek. Continue from the current position (just after the
            // head) and discard the middle using a bounded buffer.
            let mut remaining = tail_offset - FINGERPRINT_BYTES;
            let mut discard = [0u8; IO_BUFFER_BYTES];
            while remaining > 0 {
                is_cancelled(&mut cancelled)?;
                let wanted = remaining.min(discard.len() as u64) as usize;
                let read = reader.read(&mut discard[..wanted])?;
                is_cancelled(&mut cancelled)?;
                if read == 0 {
                    return Err(HashError::Io(io::Error::new(
                        io::ErrorKind::UnexpectedEof,
                        "stream shorter than expected size while skipping to tail",
                    )));
                }
                remaining -= read as u64;
            }
        }
        Err(error) => return Err(HashError::Io(error)),
    }
    is_cancelled(&mut cancelled)?;

    let mut tail = vec![0u8; FINGERPRINT_BYTES as usize];
    read_exact_cancellable(reader, &mut tail, &mut cancelled)?;
    hasher.update(&tail);

    is_cancelled(&mut cancelled)?;
    Ok(hex_digest(hasher.finalize().into()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;
    use std::sync::atomic::{AtomicUsize, Ordering};

    #[test]
    fn cancellable_full_hash_matches_existing_hash() {
        let bytes = vec![0x5a; IO_BUFFER_BYTES * 3 + 17];
        let expected =
            crate::full_sha256(&mut Cursor::new(bytes.clone()), bytes.len() as u64).unwrap();
        let actual =
            full_sha256_cancellable(&mut Cursor::new(bytes.clone()), bytes.len() as u64, || {
                false
            })
            .unwrap();
        assert_eq!(actual, expected);
    }

    #[test]
    fn cancellation_stops_full_hash_between_reads() {
        let bytes = vec![0x33; IO_BUFFER_BYTES * 8];
        let checks = AtomicUsize::new(0);
        let result =
            full_sha256_cancellable(&mut Cursor::new(bytes.clone()), bytes.len() as u64, || {
                checks.fetch_add(1, Ordering::SeqCst) >= 4
            });
        assert!(matches!(result, Err(HashError::Cancelled)));
        assert!(checks.load(Ordering::SeqCst) >= 5);
    }

    #[test]
    fn short_and_long_streams_remain_errors() {
        let short = full_sha256_cancellable(&mut Cursor::new(b"ab"), 3, || false);
        assert!(matches!(
            short,
            Err(HashError::Io(ref error)) if error.kind() == io::ErrorKind::UnexpectedEof
        ));

        let long = full_sha256_cancellable(&mut Cursor::new(b"abcd"), 3, || false);
        assert!(matches!(
            long,
            Err(HashError::Io(ref error)) if error.kind() == io::ErrorKind::InvalidData
        ));
    }

    #[test]
    fn cancellable_fingerprint_matches_existing_fingerprint() {
        let bytes = (0..400_000)
            .map(|index| (index % 239) as u8)
            .collect::<Vec<_>>();
        let expected =
            crate::content_fingerprint(&mut Cursor::new(bytes.clone()), bytes.len() as u64)
                .unwrap();
        let actual = content_fingerprint_cancellable(
            &mut Cursor::new(bytes.clone()),
            bytes.len() as u64,
            || false,
        )
        .unwrap();
        assert_eq!(actual, expected);
    }

    struct NonSeekableReader {
        inner: Cursor<Vec<u8>>,
    }

    impl Read for NonSeekableReader {
        fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
            self.inner.read(buffer)
        }
    }

    impl Seek for NonSeekableReader {
        fn seek(&mut self, _position: SeekFrom) -> io::Result<u64> {
            Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "descriptor does not support seeking",
            ))
        }
    }

    #[test]
    fn large_fingerprint_supports_non_seekable_readers() {
        let bytes = (0..400_000)
            .map(|index| (index % 239) as u8)
            .collect::<Vec<_>>();
        let expected =
            crate::content_fingerprint(&mut Cursor::new(bytes.clone()), bytes.len() as u64)
                .unwrap();
        let mut reader = NonSeekableReader {
            inner: Cursor::new(bytes.clone()),
        };

        let actual =
            content_fingerprint_cancellable(&mut reader, bytes.len() as u64, || false).unwrap();

        assert_eq!(actual, expected);
    }

    #[test]
    fn cancellation_stops_large_fingerprint_between_reads() {
        let bytes = vec![0x71; 400_000];
        let checks = AtomicUsize::new(0);
        let result = content_fingerprint_cancellable(
            &mut Cursor::new(bytes.clone()),
            bytes.len() as u64,
            || checks.fetch_add(1, Ordering::SeqCst) >= 2,
        );
        assert!(matches!(result, Err(HashError::Cancelled)));
    }

    #[test]
    fn rejects_files_below_duplicate_minimum() {
        let result = content_fingerprint_cancellable(&mut Cursor::new(vec![1; 32]), 32, || false);
        assert!(matches!(
            result,
            Err(HashError::Io(ref error)) if error.kind() == io::ErrorKind::InvalidInput
        ));
    }
}
