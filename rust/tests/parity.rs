use ohshootcleaner_core::{content_fingerprint, full_sha256};
use std::io::{Cursor, ErrorKind};

#[test]
fn fingerprint_requires_minimum_size() {
    assert_eq!(
        content_fingerprint(&mut Cursor::new(vec![0u8; 63]), 63)
            .unwrap_err()
            .kind(),
        ErrorKind::InvalidInput
    );
}

#[test]
fn exact_hash_requires_exact_reported_length() {
    assert_eq!(
        full_sha256(&mut Cursor::new(vec![1u8; 100]), 101)
            .unwrap_err()
            .kind(),
        ErrorKind::UnexpectedEof
    );
}

#[test]
fn full_hash_is_stable_across_chunk_boundaries() {
    let bytes = (0..400_123).map(|i| (i % 239) as u8).collect::<Vec<_>>();
    let a = full_sha256(&mut Cursor::new(bytes.clone()), bytes.len() as u64).unwrap();
    let b = full_sha256(&mut Cursor::new(bytes.clone()), bytes.len() as u64).unwrap();
    assert_eq!(a, b);
}
