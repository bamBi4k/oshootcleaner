# OhShootCleaner Rust core

The Rust crate contains platform-independent, performance-sensitive processing. Android framework integration remains in the Kotlin host until each native contract is ported and verified.

## Build

From this directory:

```powershell
cargo fmt --all -- --check
cargo test --all-targets
cargo clippy --all-targets -- -D warnings
cargo bench
cargo build --release
```

## Current alpha.12 scope

- Streaming SHA-256 with exact reported-length validation.
- Head/tail candidate fingerprints. These are prefilters only; large-file matches require full SHA-256.
- Duplicate candidate grouping with same-size and same-extension constraints, multilingual copy-marker normalization, weak numbered suffix handling, and stable ranking.
- Exact duplicate verification: small files use their complete fingerprint; large files require matching full SHA-256 after matching head/tail fingerprints. Missing or unreadable hashes are excluded.
- Sensitive package and excluded-path predicates.
- Pure unused-app eligibility filtering over Android UsageStats snapshots.
- App inventory processing for launcher/system classification, StorageStats aggregation, missing-stat handling and deterministic size ordering.
- Large-file metadata filtering by threshold, media category and volume scope, URI deduplication, and download/cache aggregation.
- Saturating storage-category aggregation.
- Battery fuel-gauge estimator and time-weighted smoothing.
- Data-plan usage calculations and safe filename formatting.

The pipeline benchmark exercises candidate grouping with 1k, 10k and 50k synthetic MediaStore-like rows.

This is not yet a full Rust rewrite or a JNI-integrated Android build. The current Android app remains Kotlin and must be kept intact until subsystem parity and integration are proven.

The Android host must still acquire MediaStore rows, content descriptors, usage snapshots, package metadata and permissions. Do not treat an unavailable permission or failed query as an empty successful scan.

## Safety and parity

No unsafe Rust is used. Do not report a duplicate until the complete content hash matches and the stream length is unchanged. Candidate grouping only narrows work; it does not prove file equality.

Version: 0.1.0-alpha.12
