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

## Current alpha.21 scope

- Streaming SHA-256 with exact reported-length validation, plus cooperative cancellation checks between bounded reads. Candidate fingerprinting supports the same cancellation behavior for both head and tail reads.
- Head/tail candidate fingerprints. These are prefilters only; large-file matches require full SHA-256.
- Duplicate candidate grouping with same-size and same-extension constraints, multilingual copy-marker normalization, weak numbered suffix handling, and stable ranking.
- End-to-end duplicate verification now opens candidate files through a host-supplied reader factory, fingerprints each candidate with cancellation, and fully hashes only large files with matching fingerprints. Per-file open/read failures are retained with the original file index and failing phase; cancellation discards the in-flight verification result. Only exact content matches are returned.
- Sensitive package and excluded-path predicates.
- Pure unused-app eligibility filtering over Android UsageStats snapshots.
- App inventory processing for launcher/system classification, StorageStats aggregation, missing-stat handling and deterministic size ordering.
- Foreign-app cache analysis with the Kotlin 50 MiB default threshold, self-app exclusion, system-app inclusion, explicit permission/API availability, per-package query failure accounting, and deterministic ordering.
- Large-file metadata filtering by threshold, media category and explicit internal/removable/unknown volume identity, URI deduplication, and download/cache aggregation.
- Typed analysis snapshot assembly for cache, large files, downloads, verified duplicates, unused apps and foreign caches. Each section carries an independent status: not run, complete, partial, permission denied, unsupported or failed. Partial data can be retained.
- Coordinated analysis pipeline with a reader-backed path that performs real candidate fingerprint reads and full SHA-256 verification for large matches. It reports candidate counts, per-file failures and file-operation progress, and commits completed snapshot sections incrementally. The pre-hashed input path remains available for compatibility.
- Scan lifecycle primitives provide monotonic run IDs, stale-run detection, ordered stage progress, cancellation requests and terminal states. Item-level checkpoints expose processed/total counts and observe cancellation between items. The generic item processor retains successful outputs, records individual item failures with their original indices, and aborts without publishing a partial batch when cancelled.
- The snapshot-aware pipeline commits large-file, download and duplicate sections as each stage completes. It preserves cache, unused-app and foreign-cache sections, and retains already completed pipeline sections if a later stage is cancelled. The Android host must check run identity before publishing a snapshot.
- Generic per-item scan processing supports partial success: unreadable or otherwise failed items are counted and retained as indexed failures while successful items remain available. Android adapters must map these results into the relevant AnalysisSection partial status and must not interpret a failed item as a missing or empty scan.
- Cancellable hashing returns a distinct cancellation error rather than misclassifying cancellation as an I/O failure. The reader-backed duplicate verification workflow uses these primitives for both fingerprint and full-hash passes, exposes deterministic file-operation progress, and records failures by original file index and phase. Cancellation is checked before and after each read; a single blocking read is not forcibly interrupted. Android adapters should use bounded ContentResolver descriptor reads and close the descriptor when cancellation is requested.
- Generic per-item scan processing supports partial success: unreadable or otherwise failed items are counted and retained as indexed failures while successful items remain available. Android adapters must map these results into the relevant AnalysisSection partial status and must not interpret a failed item as a missing or empty scan.
- Explicit distinction between a successful empty scan and an unavailable scan, plus aggregate completion and available-section counts.
- Saturating storage-category aggregation.
- Battery fuel-gauge estimator and time-weighted smoothing.
- Data-plan usage calculations and safe filename formatting.

The storage scan no longer guesses volume identity from a display path. The Android adapter must pass a volume classification derived from MediaStore's volume identity. Unknown volumes are included only when both internal and removable storage are enabled.

The pipeline benchmark exercises candidate grouping with 1k, 10k and 50k synthetic MediaStore-like rows.

This is not yet a full Rust rewrite or a JNI-integrated Android build. The current Android app remains Kotlin and must be kept intact until subsystem parity and integration are proven.

The Android host must still acquire MediaStore rows, content descriptors, usage snapshots, package metadata and permissions. Do not treat an unavailable permission or failed query as an empty successful scan.

## Safety and parity

No unsafe Rust is used. Do not report a duplicate until the complete content hash matches and the stream length is unchanged. Candidate grouping only narrows work; it does not prove file equality.

Version: 0.1.0-alpha.21
