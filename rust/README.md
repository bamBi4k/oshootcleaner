# OhShootCleaner Rust core

This is a staged native-core rewrite, not yet a replacement Android application.

## Architecture boundary

Android owns the application lifecycle and APIs that Rust cannot replace directly: Jetpack Compose UI, Activity/Service/Widget entry points, permissions, MediaStore, PackageManager, StorageStatsManager, WorkManager, Shizuku IPC, and accessibility-service integration. These remain in the Kotlin host while portable CPU-bound logic is moved behind a narrow JNI boundary only after parity tests exist.

The first Rust milestone ports streaming SHA-256 and the duplicate-finder candidate fingerprint primitive. The current Kotlin implementation remains the behavioral oracle.

## Build and test

Run from this directory:

    cargo test
    cargo bench
    cargo build --release

No benchmark result is claimed until these commands run on the same target hardware with the same input corpus. Criterion stores results under target/criterion.

## Performance policy

Prefer bounded streaming buffers and exact-length validation. Do not add unsafe code without a profiler-backed case and explicit safety invariants. Android framework queries and storage latency are expected to remain dominant for many scans.

## Versioning

The Rust crate uses SemVer prerelease versions. Bump the prerelease number for every committed milestone on this branch. Android versionCode/versionName remain unchanged until an integrated Android build is produced.
