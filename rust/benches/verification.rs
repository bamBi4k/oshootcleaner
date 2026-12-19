use criterion::{black_box, criterion_group, criterion_main, Criterion};
use ohshootcleaner_core::duplicate_verification::verify_candidate_files;
use ohshootcleaner_core::duplicates::{CandidateGroup, DuplicateInput};
use ohshootcleaner_core::scan_lifecycle::{ScanSession, ScanStage};
use std::io::Cursor;

fn session_at_verification() -> ScanSession {
    let session = ScanSession::new(1);
    for stage in [
        ScanStage::LargeFiles,
        ScanStage::Downloads,
        ScanStage::DuplicateCandidates,
    ] {
        session.run_stage(stage, || ()).unwrap();
    }
    session
}

fn make_files(count: usize, size: usize) -> Vec<DuplicateInput> {
    (0..count)
        .map(|index| DuplicateInput {
            canonical_key: format!("volume/path/{index}"),
            name: format!("photo-{index}.jpg"),
            size_bytes: size as u64,
            location: "DCIM/Camera".to_owned(),
            modified_time_ms: index as u64,
        })
        .collect()
}

fn make_candidate(count: usize, size: usize) -> CandidateGroup {
    CandidateGroup {
        file_indices: (0..count).collect(),
        size_bytes: size as u64,
        normalized_stem: "photo".to_owned(),
        extension: "jpg".to_owned(),
    }
}

fn benchmark_case(
    c: &mut Criterion,
    name: &str,
    files: Vec<DuplicateInput>,
    candidate: CandidateGroup,
    data: Vec<Vec<u8>>,
) {
    c.bench_function(name, |b| {
        b.iter(|| {
            let session = session_at_verification();
            let result = verify_candidate_files(
                &session,
                black_box(&files),
                black_box(std::slice::from_ref(&candidate)),
                |index| Ok::<_, ()>(Cursor::new(data[index].as_slice())),
            )
            .unwrap();

            black_box(result)
        });
    });
}

fn duplicate_verification(c: &mut Criterion) {
    let count = 4usize;

    let small_size = 64 * 1024;
    let small_data = vec![vec![0x42; small_size]; count];
    benchmark_case(
        c,
        "duplicate_verification/small_exact_matches_4x64KiB",
        make_files(count, small_size),
        make_candidate(count, small_size),
        small_data,
    );

    let large_size = 256 * 1024;
    let large_data = vec![vec![0x31; large_size]; count];
    benchmark_case(
        c,
        "duplicate_verification/large_full_hash_matches_4x256KiB",
        make_files(count, large_size),
        make_candidate(count, large_size),
        large_data,
    );

    // All files share the same sampled head and tail, but differ in the
    // middle. This exercises the full-hash rejection path.
    let mut collision_data = vec![vec![0x31; large_size]; count];
    for (index, bytes) in collision_data.iter_mut().enumerate().skip(1) {
        bytes[large_size / 2] = index as u8;
    }
    benchmark_case(
        c,
        "duplicate_verification/large_sample_matches_full_hash_differs_4x256KiB",
        make_files(count, large_size),
        make_candidate(count, large_size),
        collision_data,
    );

    // Different head bytes avoid the full-hash stage entirely.
    let mut distinct_data = vec![vec![0x31; large_size]; count];
    for (index, bytes) in distinct_data.iter_mut().enumerate().skip(1) {
        bytes[0] = index as u8;
    }
    benchmark_case(
        c,
        "duplicate_verification/large_fingerprint_misses_4x256KiB",
        make_files(count, large_size),
        make_candidate(count, large_size),
        distinct_data,
    );
}

criterion_group!(benches, duplicate_verification);
criterion_main!(benches);
