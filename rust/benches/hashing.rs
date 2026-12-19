use criterion::{black_box, criterion_group, criterion_main, BenchmarkId, Criterion, Throughput};
use ohshootcleaner_core::{content_fingerprint, full_sha256};
use std::io::Cursor;

fn hashing_benchmarks(c: &mut Criterion) {
    let mut group = c.benchmark_group("duplicate_hashing");
    for size in [64 * 1024usize, 128 * 1024, 1024 * 1024, 16 * 1024 * 1024] {
        let data = (0..size).map(|i| (i % 251) as u8).collect::<Vec<_>>();
        group.throughput(Throughput::Bytes(size as u64));
        group.bench_with_input(BenchmarkId::new("full_sha256", size), &data, |b, bytes| {
            b.iter(|| full_sha256(&mut Cursor::new(black_box(bytes)), bytes.len() as u64).unwrap())
        });
        if size > 128 * 1024 {
            group.bench_with_input(
                BenchmarkId::new("candidate_fingerprint", size),
                &data,
                |b, bytes| {
                    b.iter(|| {
                        content_fingerprint(&mut Cursor::new(black_box(bytes)), bytes.len() as u64)
                            .unwrap()
                    })
                },
            );
        }
    }
    group.finish();
}

criterion_group!(benches, hashing_benchmarks);
criterion_main!(benches);
