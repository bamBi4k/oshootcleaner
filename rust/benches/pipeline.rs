use criterion::{black_box, criterion_group, criterion_main, BenchmarkId, Criterion};
use ohshootcleaner_core::duplicates::{build_candidate_groups, DuplicateInput};

fn duplicate_candidates(c: &mut Criterion) {
    let mut group = c.benchmark_group("duplicate_candidate_grouping");
    for count in [1_000usize, 10_000, 50_000] {
        let files = (0..count)
            .map(|i| DuplicateInput {
                canonical_key: format!("volume/path/{i}"),
                name: format!("image_{}.jpg", i / 3),
                size_bytes: 4_000_000 + (i / 3) as u64,
                location: "DCIM/Camera".to_owned(),
                modified_time_ms: i as u64,
            })
            .collect::<Vec<_>>();
        group.bench_with_input(BenchmarkId::new("files", count), &files, |b, input| {
            b.iter(|| build_candidate_groups(black_box(input), 64));
        });
    }
    group.finish();
}

criterion_group!(benches, duplicate_candidates);
criterion_main!(benches);
