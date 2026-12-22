# Android integration architecture

> **Current status note (2026-12-22):** All three Android instrumentation tests passed on SM-G988B / Android 13, covering coroutine cancellation during descriptor acquisition, cancellation while a pipe-backed descriptor waits for data, and 64 repeated native session create/cancel/destroy cycles. Real MediaStore duplicate candidate and full verification parity passed for a 9,156-file snapshot. Large-file metadata parity passed for 83 rows; download aggregation parity passed for 190 rows totaling 2,121,159,006 bytes; app inventory parity passed for 452 installed packages and 404 entries; storage breakdown parity passed; and foreign-cache parity passed for 452 installed packages with 0 qualifying entries and 0 unavailable stats queries; unused-app parity passed for 452 installed packages with 55 selected entries at a 60-day threshold. Battery-time estimator JNI diagnostics are now integrated; device validation is pending. Kotlin remains authoritative for all published analysis results.

Status: Duplicate JNI and cancellation validation, large-file metadata parity, and download aggregation parity passed on the physical device. Provider-specific readiness/seekability behavior and broader multi-volume testing remain open.
Target branch: `experimental-rust`
Current core baseline: `0.1.0-alpha.25`

## Goal

Introduce the Rust core into the existing Android application incrementally, without replacing the Kotlin/Compose application or moving Android framework responsibilities into Rust. The first production vertical slice is duplicate scanning: Kotlin continues to query MediaStore and own permissions, while Rust performs candidate grouping, fingerprinting, full SHA-256 verification, and deterministic result assembly.

This document is an implementation contract for the bridge work. The descriptor-backed verifier is implemented, builds successfully for Android, and has passed non-empty real MediaStore parity plus deterministic large-file, provider-failure, and cancellation fixtures on a physical device.

## Current repository state

- The Android application is a Kotlin/Compose app in `app/`.
- Rust builds as an `rlib` and `cdylib`; the Android build remains opt-in.
- `rust/` contains a platform-independent processing core and a narrowly isolated Android JNI adapter.
- The Rust duplicate verifier accepts a host-provided reader factory (`Read + Seek`), so Android I/O can remain outside the core.
- The opt-in JNI bridge now exposes metadata-only candidate grouping and runs a synthetic candidate smoke test at app startup.
- The Kotlin `DuplicateFinder` remains the production implementation and parity reference. Opt-in JNI metadata grouping and descriptor-backed content verification are now wired as diagnostics; Kotlin results remain authoritative and are always retained.
- The Rust scan lifecycle supports run identity, ordered stages, progress, and thread-safe cancellation.

## Additional processing integrations

### Unused-app selection

Kotlin owns yearly `UsageStatsManager` queries, installed-package enumeration, launcher resolution, and user-visible result construction. The host submits one immutable snapshot to Rust, which applies the timestamp validity window, strict inactivity cutoff, self/system/launcher exclusions, and stable oldest-first ordering. The result is compared by original PackageManager index and timestamp. Physical-device parity passed on SM-G988B / Android 13 on 2026-12-22: 452 installed packages, 55 selected entries, 60-day threshold. Kotlin remains authoritative pending broader boundary and permission/failure tests.

### Battery-time estimation

Kotlin owns `BatteryManager` access and persisted last-full-charge metadata. The current Rust fuel-gauge estimator receives the same sensor snapshot as Kotlin and retains rolling current samples and frozen-counter history across calls. JNI parity remains diagnostic-only. Diagnostic builds now log charge-counter/current inputs, inferred capacity, and separate validity states for capacity, current, and counter movement. This is necessary because Android devices vary substantially in which fuel-gauge properties they expose and how reliable those readings are. The single fuel-gauge path is not sufficient as a universal strategy. Planned expansion: (1) explicit reason codes and deterministic positive/negative fixtures; (2) a percentage-trend estimator for devices without usable current/counter telemetry, with minimum sample duration, robust outlier rejection, and confidence scoring; (3) bounded persisted aggregate history for cross-session learning; (4) strategy selection/fusion with provenance rather than pretending all estimates have equal precision; (5) lifecycle, charging/discharging, reboot, clock-change, battery-saver, and vendor-variance tests. Kotlin remains authoritative until the expanded estimator passes parity and real-device validation.

## Boundary and ownership rules

### Kotlin remains responsible for Android APIs

Kotlin owns:
- MediaStore volume enumeration and cursor queries.
- Runtime/special permissions and permission-denied reporting.
- URI creation and metadata extraction.
- Candidate eligibility before submitting native metadata: scope/category toggles, directory MIME exclusion, extension rules for non-media rows, minimum-size rules, hidden-folder exclusion, download-scope exclusion, system/app-asset path exclusion, and canonical-identity construction.
- Resolving unknown/zero MediaStore sizes using the existing bounded asset-descriptor lookup before native candidate grouping.
- Opening content through `ContentResolver` / `ParcelFileDescriptor`.
- Work scheduling, foreground-service lifecycle, UI state, and persistence.
- Mapping native results and failures into existing app models.

Rust owns:
- Pure metadata candidate grouping over the already-eligible, size-resolved metadata snapshot.
- Fingerprinting and full SHA-256 verification.
- Candidate-scoped duplicate result assembly and deterministic ordering.
- Per-file verification failure accounting.
- Scan-stage progress and cooperative cancellation within Rust work.

The Rust core must not call Android APIs, retain Android objects, or infer file paths from display paths.

### Descriptor ownership

The bridge must not pass a Kotlin `InputStream` into Rust or assume a MediaStore URI is a filesystem path.

For each requested file operation, Rust calls a narrow Kotlin host callback with the original input index. Kotlin opens a fresh `ParcelFileDescriptor`, detaches its file descriptor, and transfers ownership to native code. Rust immediately wraps the transferred descriptor in an owning file type so it is closed exactly once on success, error, or cancellation.

A fresh descriptor must be opened for each fingerprint/full-hash operation. Do not duplicate one descriptor and assume the duplicate has an independent seek position: duplicated POSIX descriptors can share the underlying open-file-description offset. The bridge must also handle providers that cannot supply a seekable descriptor as an ordinary per-file failure, not as an empty file or successful scan.

## First vertical slice: Rust-backed duplicate scan

1. **Native build foundation**
   - Build the existing Rust core for Android ABIs as a shared library.
   - Keep desktop Cargo builds and tests working.
   - Isolate JNI exports and Android-specific descriptor handling from the platform-independent core.
   - Do not change the app's default duplicate-scanning path yet.

2. **Narrow JNI contract**
   - Kotlin submits immutable, already-eligible file metadata in original MediaStore encounter order. Rust converts the versioned DTOs into candidate inputs and performs candidate grouping; Kotlin retains the URI-to-original-index mapping for later descriptor callbacks.
   - Rust requests a fresh descriptor by original file index through a host callback.
   - Native results include verified groups, indexed failures, processed operation counts, and scan status.
   - Kotlin owns a scan handle and can request cancellation from another thread.
   - JNI methods validate array lengths, indices, sizes, and handle state before invoking core logic.
   - Native handles are opaque non-zero integer capabilities, never raw Rust pointers.

3. **Adapter parity tests**
   - Compare candidate groups and final verified groups against the current Kotlin implementation using the same synthetic metadata and byte streams.
   - Cover duplicate URIs, zero/unknown sizes, same-name different-size files, weak suffix chains, inaccessible providers, short reads, non-seekable descriptors, cancellation, and large-file full-hash confirmation.
   - Preserve partial-failure semantics. Permission denial or provider failure must not become an empty successful result.

4. **Opt-in Android integration**
   - Add a debug/internal feature switch to select the Rust-backed duplicate scan.
   - Keep the Kotlin implementation available as a fallback and parity oracle.
   - Compare results and timings on real devices before changing the default.
   - Remove the fallback only after device testing and parity evidence justify it.

## JNI/API design constraints

- Prefer a small, versioned bridge API over exposing Rust module structures directly.
- Use explicit primitive/array DTO fields and stable integer status codes at the JNI boundary. Keep Rust enums and generic error types internal.
- Treat all incoming Java arrays and strings as untrusted input; validate lengths, nullability, bounds, and UTF conversion.
- Do not hold JNI local references across long-running work or across threads.
- Do not store a `JNIEnv` in a Rust scan handle. JNI environment access is thread-local.
- The synchronous native scan call runs on a Kotlin I/O dispatcher. Cancellation is a separate JNI call using a thread-safe native session handle.
- Check cancellation between bounded reads and items. A single blocking provider read cannot be forcibly interrupted by the current core contract; descriptor closure and cancellation behavior must be tested on-device.
- Avoid panics crossing FFI. Convert expected failures to explicit result/status values and keep panic behavior contained at the bridge boundary.
- Keep the existing crate's `unsafe` surface as small as possible and confined to descriptor ownership / FFI code.

## Out of scope for the first slice

- Rewriting Compose UI or app navigation.
- Moving MediaStore, PackageManager, UsageStats, StorageStats, Shizuku, WorkManager, widgets, or services into Rust.
- Migrating every analysis section in one change.
- Replacing the Kotlin app module or changing the application ID, SDK levels, or permissions as part of the initial bridge.
- Claiming Android performance improvements based only on desktop synthetic benchmarks.

## Acceptance criteria

The first slice is complete only when:
- Android builds package the expected Rust shared libraries for the supported ABIs.
- Existing desktop Rust formatting, tests, Clippy, and release build remain green.
- The JNI bridge has explicit descriptor and handle ownership with no leaks or double closes.
- Kotlin and Rust produce equivalent verified duplicate results on parity fixtures.
- Cancellation, partial failures, permission denial, and stale scan results remain correctly represented.
- A real-device test confirms the Rust-backed path works with MediaStore-backed descriptors, including large files.

Until these criteria pass, the existing Kotlin implementation remains the production path.

## Stage 1: duplicate-scan contract (alpha.25)

The platform-neutral DTO and validation layer is implemented in
`src/jni_contract.rs`. The request now has an explicit conversion into Rust
candidate inputs that preserves original indices and maps Kotlin's location
ranking value without constructing filesystem paths. It defines contract version 1; explicit integer values
for status, lifecycle, stage, and failure-stage codes; immutable file metadata
in original MediaStore encounter order; a versioned request envelope;
progress, verified-group, per-file-failure, and result DTOs; and validation
for requests and original-index groups.

These are owned Rust types, not JNI or C-layout structs. The Android adapter
must explicitly convert Java arrays and strings and must not expose Rust enum
layouts or pointers to Kotlin. Descriptor transfer and actual scan execution
remain future stages.

## Stage 2: native session lifecycle

Implemented in `src/native_sessions.rs` and exposed through
`src/android_jni.rs`. The process-wide registry uses opaque non-zero
`Long` handles backed by reference-counted Rust sessions. Kotlin can create,
cancel, read progress, and destroy a session.

The progress JNI method returns a fixed seven-element `LongArray`:
`[runId, status, stage, completedStages, totalStages, processedOperations,
totalOperations]`. Status and stage values are stable integer codes defined
in `jni_contract.rs`; a null result indicates an invalid handle or JNI array
allocation/conversion failure. Cancel keeps the handle valid; destroy removes
it and requests cooperative cancellation. No descriptor handoff or scan
execution is included in this stage.

The Android adapter uses the `jni` crate for safe JNI array construction.
The existing bridge version remains 1 because the new methods are additive and
preserve the existing version method's behavior.

### Stage 3 candidate JNI entry point

`nativeBuildDuplicateCandidates` accepts parallel arrays for canonical keys,
display names, locations, sizes, and modification times, plus the minimum
size. It validates nullability, equal array lengths, non-negative numeric
metadata, and canonical identities before converting the versioned DTO into
Rust candidate inputs. Its `LongArray` response is encoded as
`[groupCount, sizeBytes, indexCount, index...]`; indices always address the
original Kotlin array order. The Kotlin wrapper validates and decodes this
payload into `RustNativeCandidateGroup` values. Kotlin remains responsible for
all MediaStore/scope eligibility filtering and URI retention. This method is
metadata-only: no descriptor is opened and no content is hashed. In Rust-enabled debug builds, `MainActivity` also runs a synthetic fixture covering a valid copy pair, extension mismatch, hidden name, blank name, and size mismatch; Logcat reports `JNI duplicate candidate smoke test PASSED` only when the returned original indices match the expected pair.


## Stage 2 device validation

Validated on a physical Android device on 2026-12-19 using the opt-in Rust
debug APK. Logcat confirmed both:

- `JNI smoke test PASSED: bridge version=1`
- `JNI session lifecycle smoke test PASSED`

This verifies shared-library loading, JNI symbol resolution, session creation,
progress retrieval, cancellation, destruction, and invalid-handle behavior.
It does not verify MediaStore descriptor transfer or native duplicate scans.

## Stage 3: adapter parity progress

The first Rust integration-test fixture suite now covers Kotlin-compatible
copy-marker suffix normalization, Kotlin's numeric-suffix bracket behavior,
canonical identity deduplication, case-insensitive names/extensions, minimum
size, and extension matching. A discovered mismatch for suffixes such as
`holiday copy 2.jpg` has been corrected in the Rust normalizer.

These fixtures codify observed Kotlin behavior but are not yet a live
cross-language test harness. Candidate eligibility is deliberately a Kotlin
host responsibility because it depends on MediaStore, Android versions,
permissions, and persisted scope settings. Before native submission, Kotlin
must preserve the existing query filters, resolve eligible zero-size media
rows using the bounded descriptor lookup, and submit the resulting immutable
snapshot in original encounter order. Rust owns candidate grouping and
content verification. Remaining work is to exercise the complete host-to-core
metadata contract, expand content/failure/cancellation parity fixtures, and
implement the descriptor-backed Android adapter. The initial Unix descriptor-ownership primitive is now in src/owned_fd.rs: it adopts a detached descriptor into an owning File, rejects negative descriptors, and documents the exclusive-transfer contract. It does not yet expose a JNI method or run hashing; those remain the next implementation steps.


## Stage 4: detached descriptor fingerprint smoke test

The JNI bridge now exposes a narrow descriptor-backed fingerprint operation.
The Kotlin host opens a private test file with ParcelFileDescriptor, transfers
ownership with detachFd(), and passes the raw descriptor and expected length
to Rust. Rust adopts it into an owning File, runs the existing cancellable
content-fingerprint implementation, and closes the descriptor when the File
is dropped. A null result indicates invalid input or a read/hash failure.

The Android startup smoke test exercises this ownership boundary against a
temporary 4 KiB file. This is an integration smoke test only: it does not yet
wire MediaStore candidate groups into verify_candidate_files, compare final
duplicate groups, or replace Kotlin's production verification path.


### Stage 3 physical-device non-empty parity validation

Validated on a physical Android device on 2026-12-19 after placing two
byte-identical 8 KiB JPG files in a MediaStore-indexed DCIM folder. The
MediaStore snapshot increased from 8,918 to 8,920 entries, and the diagnostic
reported:

```text
Real MediaStore candidate parity PASSED: files=8920, groups=1
```

This is the first non-empty real-device candidate comparison. It confirms that
Kotlin and Rust produced the same candidate group for this fixture. It does
not validate content verification or final duplicate results.

### Stage 4 device validation

Validated on the same device on 2026-12-19. Logcat confirmed:

```text
JNI detached descriptor fingerprint smoke test PASSED
```

The version, session lifecycle, and synthetic candidate smoke tests also
passed in the same launch. The detached descriptor test proves the narrow
ownership and fingerprint path for a seekable local file. It does not yet
exercise provider non-seekability, cancellation during hashing, or the
`verify_candidate_files` pipeline.


## Stage 4: JNI content verification implementation

The Rust JNI adapter now exposes a dedicated verification-session constructor
and `nativeVerifyDuplicateCandidates`. Kotlin submits the original file-size
array, candidate groups encoded as primitive `LongArray` values, and a narrow
`RustNativeDescriptorProvider` callback. The native verifier invokes
`openDetachedDescriptor(index)` for every fingerprint operation and again for
each large-file full-hash operation. Kotlin opens the URI through
`ContentResolver`, detaches the descriptor, and transfers ownership; Rust
adopts it into `File`, which closes it on every exit path.

The verification session begins at the duplicate-verification stage because
MediaStore enumeration, eligibility filtering, and candidate preparation have
already completed in Kotlin. Rust owns the stage's progress and cancellation
checkpoints. The encoded result carries verified groups, operation counts,
and per-file failures. Any open, read, seek, or metadata failure marks the
native result incomplete. The Kotlin adapter discards that entire native
result and continues with its existing verifier; it never merges partial
native groups with Kotlin output.

In Rust-enabled builds, `DuplicateFinder` now runs this native path as a
diagnostic and compares the completed native groups against Kotlin's groups.
Kotlin remains authoritative regardless of parity. This intentionally performs
additional reads during parity testing and is not a production-path switch.

Provider-failure and cancellation fixtures have now passed on the physical device. Cancellation during a blocking provider read remains unverified. Kotlin remains the authoritative production path.


### Stage 4 initial real-device content parity

Validated on a physical Android device on 2026-12-19 using the opt-in Rust
debug build. The Android Gradle task completed successfully:

```text
BUILD SUCCESSFUL
```

A real MediaStore scan containing 8,920 eligible entries reported:

```text
Real MediaStore candidate parity PASSED: files=8920, groups=1
Real MediaStore content verification parity PASSED: groups=1
```

This confirms that the Android JNI verifier can receive detached descriptors
from the MediaStore-backed URI provider, execute the Rust verification
pipeline, and match Kotlin's verified result for the observed candidate group.
A repeated scan produced the same parity result.

This validates the real MediaStore descriptor path for the observed candidate
set. The deterministic JNI fixture separately covers the large-file second-open
full SHA-256 path and multi-group mixed-content parity. The provider-failure and
cancellation fixtures have also passed on-device. Cancellation during a blocking
provider read remains unverified. Kotlin continues to own the published scan result.

### Deterministic Android JNI content-verification fixtures

The opt-in Rust-enabled app startup diagnostics now create private cache files and
submit them directly to the descriptor-backed verifier. The fixture set contains:

- Four 300,000-byte files with identical first/last 64 KiB and different middle
  contents, except for one byte-identical pair. This forces the full SHA-256
  confirmation path and verifies that matching sampled fingerprints alone do
  not create false duplicates.
- Three 16 KiB files containing one identical pair and one same-size
  different-content file. This exercises exact small-file matching.
- One unique file excluded from candidate groups.

The two candidate groups must produce exactly these verified groups:
`300000:[2,3]` and `16384:[4,5]`. The verifier must report 11 completed
operations: seven fingerprints and four full hashes. Every descriptor is
opened fresh through `ParcelFileDescriptor`, detached, and transferred to
Rust. Temporary files and the native session are cleaned up in a `finally`
block.

The fixture runs only when the APK is built with
`-PbuildRustAndroid=true`. It does not modify production scan results or
MediaStore content. On 2026-12-19, the physical-device startup log confirmed:

```text
JNI deterministic content verification fixtures PASSED: largeFullHash=true, falseMatchesRejected=true, groups=2, operations=11
```

This confirms the large-file full-hash path, rejection of sampled-fingerprint
false matches, two-group result assembly, and the expected operation count.


### Stage 4 provider-failure and cancellation fixtures

Two additional opt-in startup fixtures now exercise JNI failure semantics:

- **Provider failure:** two independent candidate groups are submitted. One group contains readable identical files; the other has one descriptor request deliberately rejected by the Kotlin callback. The result must report `IO_FAILURE`, exactly one failed file, retain only the unaffected verified group, and report all four attempted fingerprint operations. The native session lifecycle may complete, but the result must remain incomplete so the Kotlin adapter rejects it as a publishable result and retains its fallback.
- **Cancellation:** the descriptor callback requests cancellation on the active native session and then returns an unavailable descriptor. The next Rust progress checkpoint must observe cancellation, the JNI call must return no result, and session progress must show `CANCELLED` with the three Kotlin-owned stages still completed.

These fixtures do not interrupt a blocking provider read. They validate cancellation propagation at the descriptor-acquisition/checkpoint boundary. Cancellation during a live provider read remains a separate device-level reliability test.


### Stage 5: large-file metadata JNI diagnostic

The Android bridge now exposes nativeFilterLargeFiles. It accepts parallel URI,
location, size, and host-classified volume-code arrays plus the threshold and
volume-scope flags. The result is a list of indices into the original snapshot,
ordered by descending size while preserving encounter order for equal sizes.
The JNI adapter validates array lengths, non-negative sizes, volume codes, and
the returned index representation.

In Rust-enabled builds, StorageAnalyzer.bigFiles() submits its existing
MediaStore rows to this path and compares the returned indices with Kotlin's
already-filtered, deduplicated, sorted result. Kotlin remains authoritative;
the diagnostic logs either Large-file metadata parity PASSED or a mismatch.
Media-category selection and MediaStore enumeration remain Kotlin-owned.

Compatibility limitation: the current Kotlin large-file path classifies
internal versus SD-card storage using location-string heuristics. The diagnostic
passes that same classification to Rust so it can reproduce existing behavior;
it does not claim that this is authoritative MediaStore volume identity.
A later adapter revision must query and preserve actual volume identity before
Rust takes ownership of volume selection. The current BigFile DTO also does
not retain whether a row came from the image, video, or audio collection, so
category filtering remains on the Kotlin side for this stage.

The Rust host suite includes a stable equal-size ordering fixture. Physical
device parity for the new JNI entry point is pending.


### Stage 7: app inventory JNI diagnostic

The bridge exposes `nativeBuildAppInventory` over an immutable snapshot assembled
by Kotlin. The adapter submits parallel package-name, label, application-flag,
launcher-presence, self-package, stats-availability, and app/data/cache byte
arrays. Rust applies the platform-independent inventory policy and returns
rows encoded as:

```
[rowCount, originalIndex, totalBytes, appBytes, dataBytes, cacheBytes, isUserApp, ...]
```

The JNI boundary validates all array lengths, boolean-like integer fields,
non-negative storage values, unique package names, and output integer ranges.
The Kotlin wrapper validates record length, unique/in-range original indices,
non-negative sizes, and classification values.

In `AppSizeScanner`, Kotlin remains responsible for PackageManager and
StorageStatsManager calls and for the published result. The opt-in diagnostic
compares Rust row order, original package identity, all storage components,
total bytes, and user-app classification with the existing Kotlin output.
Kotlin's current behavior includes the cleaner app itself, so the diagnostic
does not exclude the host package. Equal-size rows preserve PackageManager
encounter order, matching Kotlin's stable `sortedByDescending` behavior.
The diagnostic skips comparison if negative or overflowing storage values
would make the current Kotlin arithmetic differ from Rust's saturating
aggregation. Physical-device parity passed on SM-G988B / Android 13 on
2026-12-22: 452 installed packages processed and 404 inventory entries matched.

### Stage 6: download aggregation JNI diagnostic

The bridge now exposes `nativeSummarizeDownloads`. Kotlin continues to query
`MediaStore.Downloads` and submits parallel arrays containing file sizes and
timestamps converted from `DATE_ADDED` seconds to milliseconds. Rust returns
`[count, totalBytes, oldestTimestampMs]` using saturating byte aggregation.
The timestamp minimum includes zero, matching the current Kotlin implementation.

The Kotlin wrapper validates array lengths and rejects negative values. The
diagnostic skips comparison if the input contains negative metadata, timestamp
conversion would overflow, or Kotlin's existing byte-total addition would
overflow; this avoids claiming parity after changing the reference semantics.
Kotlin remains authoritative and no native result is published. Physical-device
parity passed on SM-G988B / Android 13 on 2026-12-22: 190 rows and
2,121,159,006 total bytes.

### Stage 8: storage breakdown JNI diagnostic

The bridge exposes `nativeCalculateStorageBreakdown`, which accepts the
completed Kotlin aggregate measurements: total used bytes, app bytes, cache
bytes, media bytes, download bytes, and the two permission/access flags.
Rust applies the existing `calculate_storage_breakdown` core function and
returns the five category/remainder values plus the access flags.

`StorageBreakdownManager.compute()` continues to own all Android framework
queries and constructs the published Kotlin result. In Rust-enabled builds it
compares that result against the native calculation. The adapter rejects
negative inputs and skips comparison if the accounted-byte sum would overflow
Kotlin's signed `Long` arithmetic. The JNI boundary validates non-negative
measurements and boolean values and contains panics. No Rust result is
published. Physical-device parity passed on SM-G988B / Android 13 on
2026-12-22: `usedBytes=97,533,435,904`.

### Stage 9: foreign-app cache analysis JNI diagnostic

The bridge exposes `nativeFindForeignCaches` over one Kotlin-owned
PackageManager/StorageStatsManager snapshot. The input includes package names,
labels, cache bytes (`-1` means a failed per-package stats query), self-app
flags, label-resolution flags, availability code, and the inclusive minimum
cache threshold. The response is
`[availabilityCode, unavailableStatsCount, entryCount, originalIndex, cacheBytes, ...]`.

The Rust core excludes the host package, retains both system and user apps,
counts unavailable non-self stats separately from zero-byte caches, applies
the threshold, and preserves PackageManager encounter order for equal-size
rows. A qualifying label lookup failure is omitted without incrementing the
unavailable stats count, matching the existing Kotlin try/catch behavior.
Kotlin continues to query Android APIs and publish its own sorted result; it
compares exact original package indices and cache byte values. Usage Access
denial and unsupported API availability are represented explicitly.

Physical-device parity passed on SM-G988B / Android 13 on 2026-12-22:
452 installed packages, 0 qualifying entries, and 0 unavailable per-package
stats queries. This validates the real-device empty-result path and exact
snapshot comparison. Kotlin remains authoritative and no Rust result is
published. Positive-result, threshold-boundary, unavailable-query,
label-resolution-failure, Usage Access denial, and equal-size tie cases remain
important edge cases; deterministic core/JNI fixtures should cover them, with
additional device coverage where practical.

### Stage 10: unused-app selection JNI diagnostic

The bridge exposes `nativeFindUnusedApps` over one Kotlin-owned snapshot of
PackageManager applications and yearly UsageStats timestamps. Kotlin performs
the Android queries and launcher-intent resolution; Rust receives package
identity, ApplicationInfo flags, launcher eligibility, self-app status, and
last-used timestamps. A timestamp of `-1` represents no positive yearly
UsageStats value.

The Rust core excludes the host app and system-only packages, requires a
launcher activity, rejects timestamps before 2010 and timestamps more than
60 seconds in the future, applies the strict inactivity cutoff, and orders
results oldest-first while preserving PackageManager encounter order for
equal timestamps. JNI returns original snapshot indices and timestamps.
Kotlin compares each selected package and timestamp against its own sorted
result and continues to publish only the Kotlin result.

The diagnostic is integrated but host tests, Android build, and physical-device
parity validation are pending. No Rust result is published.
