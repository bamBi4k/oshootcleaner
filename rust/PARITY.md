# OhShootCleaner parity inventory

Reference commit: fba845caf3cfdb1e446a7737c3e5817fb1f3b557 on vgui-theme-experiment.

The app is Android-only (minSdk 26, targetSdk 34). It has no public CLI or HTTP API. Its externally observable contracts are Android components, permissions, intents/shortcuts, Quick Settings tile, home-screen widgets, localized resources, and persisted preferences.

## Functional areas to preserve

- Dashboard: memory, storage, battery, temperature, thermal state, network usage, CPU, quick boost.
- Analysis: duplicate detection, large-file scan, unused-app scan, cache and download summaries, media/storage scopes, progress reporting, sorting and deletion safety.
- Storage: per-app usage, cache breakdown, storage cleanup navigation, media/file previews.
- Performance: power presets, process limits, DND, Shizuku-backed actions and confirmation behavior.
- Battery: health, temperature, charge estimates and system settings shortcuts.
- Permissions: runtime and special-access onboarding, Shizuku state and accessibility setup.
- Settings: theme/mode, locale, auto-clean scheduling, preferences, about and Easter egg.
- Background: WorkManager jobs, accessibility service, foreground scan service, Quick Settings tile and three widget families.
- Safety: sensitive package exclusions, no false duplicate positives, permission-aware unavailable states, and no false claims about system cache deletion.

## Rust ownership in alpha.25

- Battery fuel-gauge calculations, data-plan math, storage breakdown arithmetic, and analysis sorting/search are implemented as pure Rust helpers.
- App inventory processing classifies launcher/system apps, combines supplied StorageStats snapshots, excludes self/missing/zero-stat entries, and deterministically ranks by footprint.
- Storage scan processing filters large-file metadata by threshold, media category and explicit storage-volume identity; removes duplicate URIs; ranks by size; and summarizes download/cache totals.
- Foreign-app cache analysis applies the Kotlin 50 MiB default threshold, excludes the current app, includes system and user apps, reports permission/API availability separately from empty results, counts unavailable per-package stats, and deterministically sorts results.
- Analysis snapshot assembly now represents cache, large files, downloads, verified duplicates, unused apps and foreign caches as independent sections. Each section distinguishes not-run, complete, partial, permission-denied, unsupported and failed states; partial data can be retained after a failure.
- Coordinated analysis processing connects large-file filtering, download aggregation, duplicate candidate grouping, and content verification. Its reader-backed path opens each candidate through a host-supplied reader factory, fingerprints files with cancellation, and fully hashes large-file fingerprint matches. It reports candidate counts, deterministic file-operation progress, and per-file open/read failures by original index and phase. The snapshot pipeline commits successful duplicate groups as Complete or Partial and leaves the previous duplicate section untouched if verification is cancelled. A pre-hashed compatibility path remains available.
- Scan lifecycle primitives provide monotonic run IDs, stale-run detection, ordered stage progress, cancellation requests and terminal states. Item-level checkpoints expose processed/total counts and observe cancellation between items. The generic item processor preserves successful items and records indexed per-item failures, while cancellation aborts the stage without returning a partial batch. The snapshot-aware pipeline commits each completed section independently, preserving unrelated sections and completed results if a later stage is cancelled. The host must reject stale run IDs before publishing. Android enumeration and hashing adapters must call checkpoints between individual files and map item failures into partial section statuses. Streaming SHA-256 and head/tail candidate fingerprinting expose cancellable variants that check between reads and distinguish cancellation from I/O failure. End-to-end duplicate verification now opens each candidate through a host-provided reader factory, fingerprints candidate files, performs full SHA-256 only for matching large-file fingerprints, reports indexed open/read failures by phase, and tracks file-operation progress. Cancellation aborts the verification stage without publishing its partial result. Android detached descriptors are wrapped in a poll-based reader that checks cancellation at 50 ms intervals while waiting for readability, including pipe-backed descriptors. Descriptors with unsupported polling fail safely rather than entering an unbounded blocking read. Device validation across provider descriptor types remains required.
- A successful empty result is explicitly different from an unavailable result. The snapshot reports whether all sections completed and how many sections returned usable data.
- Storage volume classification is explicit. Display paths are presentation data only; the Android adapter must map MediaStore volume identity to internal, removable, or unknown.
- Rust is integrated into the Android app through an opt-in JNI diagnostic path. Kotlin submits eligible duplicate metadata and detached MediaStore descriptors; Rust performs candidate grouping and content verification. Kotlin remains the production implementation and authoritative result publisher until the migration gates are met.

The duplicate candidate normalizer is tested against marker boundaries to avoid stripping ordinary words such as copycat. Candidate buckets remain pre-verification only.

- Duplicate candidate preparation: exact-size/name/extension buckets, localized copy-marker normalization, weak numeric suffix joining, deterministic ranking and result ordering.
- Duplicate candidate grouping uses per-bucket raw-stem membership counts and one final bucket rebuild for weak numeric-suffix reassignment. This avoids repeated vector scans/removals on high-cardinality copy groups while preserving sequential suffix eligibility and deterministic ordering. Criterion includes 1,000, 10,000 and 50,000-file weak-suffix workloads.
- Exact duplicate verification: small files use their complete fingerprint; large files require matching full SHA-256 after matching head/tail fingerprints.
- Safety predicates: sensitive package tokens and hidden/download/system path checks.
- Usage analysis: pure eligibility filtering for snapshots supplied by Android UsageStats.
- Storage aggregation: saturating category totals.
- Streaming SHA-256 and head/tail candidate fingerprints.

## Still owned by Kotlin/Android

- All Android framework access: MediaStore, ContentResolver, PackageManager, UsageStatsManager, StorageStatsManager, BatteryManager, ActivityManager and network stats.
- Compose UI, theme rendering, navigation, localized resources and Android lifecycle.
- Permissions, Shizuku IPC, WorkManager, accessibility service, foreground scan service, Quick Settings tile and widgets.
- File descriptor acquisition and SAF/document-provider access.

## Edge cases

- API 26 through current Android releases; scoped storage and media permission behavior varies by API.
- Internal and removable volumes may disappear or be unavailable mid-scan.
- MediaStore rows may have missing/zero size, missing path, stale URI, unreadable descriptor, or OEM-inconsistent MIME/media types.
- Files can change between enumeration, fingerprint and full-hash stages. Exact byte count and full SHA-256 confirmation are required.
- Duplicate name normalization is multilingual and must not merge unrelated names.
- Hidden folders, app/system assets, downloads (when excluded), and sensitive apps must retain current exclusions.
- Shizuku may be unavailable, revoked, or die during an operation.
- Background operations may be stopped by Android process death or battery restrictions.
- Permission denial must remain distinguishable from a valid empty result.
- Widgets and scheduled jobs must survive process recreation and locale/theme changes.

## Benchmark baseline

No valid Android hardware baseline has been collected yet. The existing Criterion suite measures Rust hashing, candidate grouping, and synthetic verification, but those desktop/synthetic results are not an Android Kotlin-versus-Rust comparison. Before switching any feature's production path, capture the Kotlin reference on the same physical device and the same immutable input snapshot, then run the Rust implementation against that exact snapshot. Measure per-stage and end-to-end wall time, bytes read, files/operations processed, throughput, peak and steady-state memory, CPU time where available, and repeat-run variance. Separate cold-cache and warm-cache runs, keep device thermal/battery conditions controlled, and report medians plus spread over multiple repetitions. Do not include the diagnostic double-execution path in end-to-end timing. Never compare a desktop benchmark to Android and call it an Android speedup.


## Duplicate adapter parity work (Stage 3)

The first Rust integration fixture suite is in
`tests/duplicate_candidate_parity.rs`. It records the current Kotlin
`DuplicateFinder` behavior for:

- Copy-marker suffix forms with numeric suffixes, including
  `copy 2`, `copy(2)`, and `copy-2`.
- Kotlin's numeric suffix regular-expression behavior for bracket pairs.
- Canonical identity deduplication and case-insensitive candidate names.
- Minimum size and extension boundaries.

The Rust normalizer was adjusted to match the Kotlin suffix rules found during
source comparison. This is a staged parity suite, not a live Kotlin-vs-Rust
execution harness; Android row eligibility and final result presentation still
need their own fixtures and adapter contract checks.

### Content-verification parity fixtures

The shared hashing contract uses the Kotlin 128 KiB boundary exactly:
files at or below 128 KiB use a full SHA-256 fingerprint; larger files use
SHA-256(head 64 KiB + 0x01 + tail 64 KiB), then require a full SHA-256 match
before reporting duplicates. Integration fixtures cover the exact boundary,
the first byte above it, the head/separator/tail digest layout, and the
important distinction that a matching large-file fingerprint does not waive
the full-stream byte-count check.

The Android reader adapter must preserve the Kotlin fallback behavior: try a
readable filesystem path when available, but fall back to opening the MediaStore
URI if the path is unavailable, unreadable, stale, or fails verification.
Each open must provide a fresh reader. The Rust core reports open/read/length
failures per file and continues other candidates; cancellation aborts the
verification stage without publishing its in-flight result.
