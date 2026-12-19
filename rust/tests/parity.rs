use ohshootcleaner_core::{
    content_fingerprint, full_sha256, FINGERPRINT_BYTES, FINGERPRINT_FULL_THRESHOLD,
};
use sha2::{Digest, Sha256};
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

#[test]
fn kotlin_fingerprint_threshold_uses_full_hash_at_128_kib() {
    let size = FINGERPRINT_FULL_THRESHOLD as usize;
    let bytes = (0..size)
        .map(|index| (index % 251) as u8)
        .collect::<Vec<_>>();

    let fingerprint = content_fingerprint(&mut Cursor::new(bytes.clone()), size as u64).unwrap();
    let full_hash = full_sha256(&mut Cursor::new(bytes.clone()), size as u64).unwrap();

    assert_eq!(fingerprint, full_hash);
}

#[test]
fn kotlin_fingerprint_switches_to_head_separator_tail_above_128_kib() {
    let size = FINGERPRINT_FULL_THRESHOLD as usize + 1;
    let bytes = (0..size)
        .map(|index| (index % 239) as u8)
        .collect::<Vec<_>>();
    let head_end = FINGERPRINT_BYTES as usize;
    let tail_start = size - FINGERPRINT_BYTES as usize;

    let mut expected = Sha256::new();
    expected.update(&bytes[..head_end]);
    expected.update([0x01]);
    expected.update(&bytes[tail_start..]);
    let expected = format!("{:x}", expected.finalize());

    let actual = content_fingerprint(&mut Cursor::new(bytes.clone()), size as u64).unwrap();
    assert_eq!(actual, expected);
}

#[test]
fn large_fingerprint_match_still_requires_exact_full_stream_length() {
    let expected_size = FINGERPRINT_FULL_THRESHOLD + 1;
    let bytes = vec![0x5a; expected_size as usize + 1];

    // The head/tail sample intentionally covers only the reported-size window,
    // just as Kotlin's stream sampler does. The subsequent full hash must reject
    // a stream that contains an extra byte.
    assert!(content_fingerprint(&mut Cursor::new(bytes.clone()), expected_size).is_ok());
    assert_eq!(
        full_sha256(&mut Cursor::new(bytes), expected_size)
            .unwrap_err()
            .kind(),
        ErrorKind::InvalidData
    );
}
