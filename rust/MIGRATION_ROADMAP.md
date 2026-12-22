# Rust migration roadmap

## Goal and migration rules

Move the application's platform-independent processing and performance-sensitive logic into Rust incrementally. Keep Kotlin as the Android framework and UI host for MediaStore, ContentResolver, PackageManager, UsageStatsManager, StorageStatsManager, permissions, Compose, services, widgets, WorkManager, Shizuku, and lifecycle integration.

Do not rewrite the whole application in one step. Each feature must have a stable host/core contract, parity evidence, failure semantics, cancellation/stale-result protection where applicable, and measured device performance before its Kotlin implementation can be retired.

Kotlin remains the production authority until a feature independently passes its acceptance gates. The diagnostic Rust path must never publish incomplete or unverified results.

## Current milestone

**Duplicate verification: opt-in JNI diagnostic integration validated on a physical device.**

Validated:
- Android shared-library loading and JNI bridge version.
- Native session creation, progress, cancellation, destruction, and invalid handles.
- Rust duplicate candidate grouping against Kotlin on a real MediaStore snapshot.
- Detached descriptor ownership and real MediaStore descriptor reads.
- Small-file fingerprints and large-file head/tail fingerprints followed by full SHA-256 confirmation.
- False-match rejection, provider-failure reporting, and fallback retention.
- Kotlin coroutine cancellation forwarded to JNI while verification is active in the descriptor-provider callback; cancelled results are discarded and the session is destroyed safely.
- Descriptor reads now use a cancellation-aware `poll` loop with 50 ms intervals, allowing cancellation while pipe-backed/provider reads are waiting for data.
- Host tests cover cancellation with the peer still open, plus successful pipe payload reads and EOF handling.
- Android instrumentation covers cancellation with a pipe writer deliberately left open, and now includes a 64-iteration create/cancel/destroy handle-isolation stress test. The latest additions require a fresh local test run.
- All three Android instrumentation tests passed on SM-G988B / Android 13 on 2026-12-22, including pollable-descriptor cancellation and the 64-iteration session lifecycle stress test.
- Rust host tests passed: 14 unit tests and 6 parity tests on 2026-12-22.
- Real MediaStore candidate and full duplicate-verification parity passed on a 9,156-file snapshot on 2026-12-22.

Still open:
- Stress provider descriptors with different seekability/readiness behavior; `poll` support and readiness semantics can vary by descriptor type.
- Repeated cancellation/session lifecycle stress under longer-running workloads.
- Broader real-device datasets, multiple storage volumes, provider edge cases, and repeated parity runs.
- Same-device Kotlin reference benchmarks and Rust-versus-Kotlin comparisons.
- Production-path switch. Kotlin remains authoritative.

## Feature migration order

### 1. Duplicate detection

- Finish stress, lifecycle, provider-failure, and stale-run validation.
- Expand real-device parity beyond the currently observed candidate groups.
- Test internal/removable volumes, missing and zero sizes, non-seekable providers, unreadable/stale URIs, large files, changing files, hidden/system/download exclusions, and cancellation.
- Build an isolated same-device Kotlin-versus-Rust benchmark harness.
- Switch to Rust only after parity and reliability acceptance; retain a safe fallback until the new path has a proven rollback strategy.

### 2. Analysis metadata processing

**In progress: large-file filtering and download aggregation have opt-in JNI diagnostic paths.** Kotlin still owns MediaStore collection queries, permission behavior, category selection, and published results. In Rust-enabled builds, the host submits the same already-enumerated rows to Rust; Rust applies the inclusive size threshold, the host-provided legacy volume classification, URI deduplication, and stable descending-size ordering. The original Kotlin indices are compared against Rust's output and logged. No Rust result is published.

The first adapter intentionally mirrors the current Kotlin path-string volume heuristic rather than pretending it has authoritative MediaStore volume identity. The next step is to improve the Android adapter and define real multi-volume semantics before migrating volume selection. Category selection remains Kotlin-owned because the current BigFile DTO does not retain the originating MediaStore category.

The download aggregation JNI path accepts parallel size and millisecond-timestamp arrays and returns count, total bytes, and the minimum timestamp. Kotlin still performs the MediaStore query and remains authoritative; the opt-in diagnostic compares the exact result for non-negative rows whose Kotlin total does not overflow. Zero timestamps are retained as the minimum, matching the current Kotlin implementation. **Device parity passed on SM-G988B / Android 13 on 2026-12-22: 190 rows, 2,121,159,006 total bytes.**

Next: cover large-file empty/tied-size/duplicate-URI and storage-scope edge cases. Replace path-based volume classification only after the Android adapter supplies actual MediaStore volume identity. Android continues to own MediaStore queries, permissions, URI construction, and zero-size resolution. Reconcile MIME/extension, path, and overflow semantics before any production-path switch.

### 3. App inventory and unused-app selection

**Device parity validated:** AppSizeScanner has an opt-in Rust JNI parity path. Kotlin still owns installed-package enumeration, launcher resolution, StorageStatsManager queries, cache handling, and published results. It submits package names, labels, flags, launcher presence, and optional per-package storage snapshots to Rust. Rust applies the existing user-app classification, excludes unavailable/zero-footprint rows, aggregates app/data/cache bytes, and performs stable descending-size ordering. The Kotlin adapter compares every returned row and original package index against its own result. The current Kotlin behavior includes the cleaner app itself, so this adapter deliberately does not mark the host package as self. On SM-G988B / Android 13, device parity passed on 2026-12-22: 452 installed packages processed and 404 inventory entries matched.

Next: add fixtures for permission denial, per-package query failures, zero footprints, updated system apps, and equal-size ordering. PackageManager, launcher resolution, UsageStats, and StorageStats queries remain Kotlin-owned. Preserve unavailable/permission-denied states rather than converting them into empty results.

### 4. Storage and cache analysis

**Storage breakdown: device parity validated.** Kotlin continues to query Android storage statistics, StorageStatsManager, and MediaStore, then submits completed aggregate measurements and permission states to Rust. Rust calculates category/remainder values. The Kotlin adapter compares category bytes, remainder, and access flags, while skipping inputs where negative values or Kotlin Long overflow would change reference semantics. Physical-device parity passed on SM-G988B / Android 13 on 2026-12-22: `usedBytes=97,533,435,904`. Kotlin remains authoritative; this is still a diagnostic calculation, not a production-path switch.

**Foreign-app cache analysis: JNI diagnostic validated on device.** The Rust adapter consumes one immutable Kotlin snapshot containing package identity, cache bytes (`-1` for unavailable queries), self-app status, and label-resolution status. It returns explicit availability, unavailable-query count, and ordered original indices with cache byte values. Kotlin retains the production result and compares exact package order and bytes. Qualifying label lookup failures are omitted without being counted as failed StorageStats queries; below-threshold rows do not require label resolution. System and user packages remain eligible, the self package is excluded, and the threshold is inclusive. On SM-G988B / Android 13 on 2026-12-22, device parity passed for 452 installed packages, with 0 qualifying entries and 0 unavailable per-package stats queries. This validates the empty-result path and complete snapshot comparison; positive-result, threshold-boundary, label-failure, and equal-size tie behavior remain covered by core fixtures and should receive additional device coverage where practical. Kotlin remains authoritative.

**Unused-app selection: JNI diagnostic validated on device.** Kotlin continues to query the yearly UsageStats aggregate and PackageManager, including launcher resolution. It submits the exact installed-package snapshot, application flags, launcher eligibility, self-package marker, and last-used timestamp to Rust. Rust applies the 2010 placeholder cutoff, 60-second future tolerance, strict inactivity threshold, system/updated-system rules, and stable oldest-first ordering. The JNI result carries original PackageManager indices and timestamps for exact comparison. On SM-G988B / Android 13 on 2026-12-22, device parity passed: 452 installed packages, 55 selected entries, 60-day threshold. Kotlin remains authoritative. Empty history, permission denial, exact timestamp boundaries, updated-system apps, equal timestamps, and repeated real-device runs remain additional validation targets.

**Battery-time estimation: capability diagnostics added; estimator redesign in progress.** Kotlin continues to own `BatteryManager` access and remains authoritative. Diagnostic builds now log the raw charge-counter/current inputs, inferred capacity, and independent capacity/current/counter validity states so missing vendor telemetry can be distinguished from implausible telemetry. The current fuel-gauge strategy is intentionally conservative but too restrictive to serve as the only strategy: a valid estimate must not depend on every manufacturer exposing both usable `CHARGE_COUNTER` and `CURRENT_NOW` values. Next milestones: (1) add explicit reason codes and deterministic positive/negative fixtures; (2) implement a percentage-trend estimator using timestamped observations, robust outlier rejection, minimum observation span, and confidence scoring; (3) persist bounded, privacy-preserving aggregate history so estimates improve across sessions; (4) fuse or select strategies without double-counting correlated signals; (5) validate charge/discharge transitions, screen-off gaps, reboot/time changes, low/high battery levels, battery saver, and manufacturer-specific missing/stale readings; (6) expose confidence and estimate provenance in the UI. Do not silently substitute a weak estimate for a strong one. Kotlin remains authoritative until parity, fallback, lifecycle, and real-device validation pass.

### 5. Remaining processing domains

Review battery calculations, network/data-plan calculations, sorting/search, filename formatting, safety predicates, and other existing Rust modules. Integrate each only where the Rust implementation has a clear ownership boundary and a measurable or maintainability benefit. Avoid JNI calls for trivial work when boundary/conversion overhead exceeds the processing cost.

### 6. Android host reduction

After feature-by-feature migration, Kotlin should primarily coordinate Android APIs, permissions, UI, lifecycle, persistence, and native calls. This is the end state, not a reason to move Android framework APIs into Rust.

## Benchmark protocol

The benchmark goal is to quantify the real application improvement, not merely the speed of isolated Rust functions.

### Reference baseline

Before replacing a Kotlin feature, capture its current implementation on the target physical device. Use the same device, OS version, permissions, storage state, immutable input snapshot, and output contract for both implementations. Save the raw run data and environment metadata in the repository or benchmark artifacts.

### Measurements

For each feature and for the complete analysis workflow, record:
- End-to-end wall-clock duration.
- Per-stage wall-clock duration.
- Files/items and operations processed.
- Bytes read and written, where applicable.
- Throughput (files/s and MiB/s where meaningful).
- Peak and steady-state memory.
- CPU time/utilization where available.
- Cancellation response time and cleanup time.
- Result parity and failure counts.

### Test conditions

- Separate cold-cache and warm-cache runs.
- Use representative small, medium, and large datasets, including realistic duplicate prevalence and large-file distributions.
- Run multiple repetitions; report median and spread, not the single fastest run.
- Keep thermal state, battery state, background activity, and power mode consistent; record them.
- Benchmark release-optimized builds for performance claims.
- Do not time the current diagnostic double-execution path as if it were either implementation alone.
- Keep desktop Criterion results separate from Android device measurements.

### Reporting

Report per-feature speedup as Kotlin median divided by Rust median for the same workload. Report end-to-end application speedup separately. Also report absolute time saved, memory change, and any regressions. Do not claim a whole-app multiplier from a single hash or microbenchmark.

## Production acceptance gate

A feature can become Rust-authoritative only when all applicable checks pass:

1. Exact output parity on deterministic fixtures and representative device data.
2. Correct behavior for permission denial, empty data, partial failures, invalid metadata, and provider/API errors.
3. Cancellation and stale-run protection, with no partial result publication.
4. Descriptor/resource ownership and cleanup verified under normal, failure, and cancellation paths.
5. No unacceptable memory, battery, thermal, or latency regression.
6. Same-device benchmark results recorded against the Kotlin reference.
7. Kotlin fallback/rollback remains available until the Rust path has accumulated sufficient real-world confidence.

