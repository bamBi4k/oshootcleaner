# OhShootCleaner Rust Migration Status

**Branch:** `experimental-rust`  
**Status date:** 2026-12-23  
**Current milestone:** Rust-backed Analysis state, search/sort, cleanup projections, and duplicate-verification reliability  
**Production authority:** Kotlin owns Android framework access and Compose rendering; Rust supplies validated Analysis search, sort, and post-deletion state projections.

This document is the working migration map for the Rust branch. It records what has
been implemented, what has been validated on the host/device, the intended end
state, and the next safe migration steps. A source change is not considered
validated merely because it has been committed.

## 1. End goal

Move the application’s computational and application-state logic into a
framework-independent Rust core, then progressively move UI rendering and
interaction into Rust when the Android UI strategy is mature and proven.

The intended end state is:

- Rust owns application/domain models, state transitions, analysis orchestration,
  scanning algorithms, duplicate detection and verification, aggregation,
  sorting, formatting, and other portable business logic.
- Rust owns the canonical in-memory application state and analysis snapshots.
- Rust eventually owns UI composition/rendering and interaction logic, using a
  renderer that is not coupled to the current Compose implementation.
- A thin Android platform adapter provides Android-only capabilities: framework
  queries, permissions, MediaStore, PackageManager, UsageStats, StorageStats,
  content URI descriptor access, lifecycle integration, notifications, and
  platform services.
- The Android adapter transports typed data and events across a narrow JNI/NDK
  boundary. Android framework objects do not leak into the portable Rust core.
- Kotlin/Compose is reduced in stages to platform integration and, eventually,
  can be replaced as the UI renderer without rewriting the domain layer.

The migration is deliberately incremental. Kotlin remains the production
authority until each replacement has parity coverage, failure-path coverage,
and real-device validation. No current milestone silently switches production
behavior to Rust.

## 2. Target architecture

The diagram shows the intended long-term separation. Dashed boundaries are
migration seams, not claims that every component is already implemented.

```mermaid
flowchart TB
    User[User]
    subgraph Android["Android platform"]
        Platform["Android platform adapter\nPermissions · MediaStore · PackageManager\nUsageStats · StorageStats · URI descriptors"]
        Services["Android services\nLifecycle · notifications · intents"]
    end

    subgraph Rust["Rust application layer"]
        Bridge["Narrow JNI boundary\nTyped inputs · outputs · cancellation"]
        State["Application state and domain models\nAnalysisDataSnapshot · section outcomes"]
        Orchestration["Analysis orchestration\nRun lifecycle · stage commits · recovery"]
        Core["Portable Rust core\nScanning · hashing · duplicate verification\nAggregation · sorting · formatting"]
        Ui["Future Rust UI layer\nRendering · navigation · interactions"]
    end

    Compose["Current Kotlin / Compose UI\nTemporary renderer and publication owner"]

    User --> Compose
    Compose <-->|Current migration bridge| Bridge
    Platform <--> Bridge
    Services <--> Platform
    Bridge <--> State
    Orchestration --> State
    Orchestration --> Core
    Core <--> State
    Ui <--> State
    Ui --> User
```

### Ownership rules

| Concern | Intended owner |
|---|---|
| Android framework APIs and permission prompts | Android adapter |
| Portable algorithms and business rules | Rust core |
| Canonical application and analysis state | Rust |
| Analysis run lifecycle and section outcomes | Rust |
| JNI marshaling and Android object conversion | Android adapter |
| Current UI rendering and publication | Kotlin/Compose, temporarily |
| Future UI rendering and interaction | Rust UI layer, after separate feasibility validation |

The Rust core must not depend on Compose, Android classes, JNI types, or Android
URI parsing. URI strings are opaque platform identifiers in the core. Rust may
retain and compare them, but Android remains responsible for resolving/opening
them.

## 3. Current migration status

### Validated foundations

The following work has been implemented and previously validated through Rust
tests, Clippy, Android builds, and/or device parity logs as noted in the project
migration history.

| Area | Rust responsibility | Validation status |
|---|---|---|
| Duplicate candidate filtering and grouping | Candidate construction, fingerprints, grouping and suffix handling | Host parity tests and device parity passed |
| Duplicate content verification | Candidate construction, fingerprinting, full SHA-256, descriptor ownership, per-file failures and cancellation | Real MediaStore small/large fixtures and parity passed; host tests/benchmarks, Clippy, Android build and descriptor-open failure instrumentation passed |
| Detached descriptor hashing | Hash Android-provided file descriptors without moving URI access into Rust | Device smoke tests passed |
| Download aggregation | Count, byte totals and oldest timestamp | Device parity passed |
| App inventory | Filter/sort app metadata supplied by Kotlin | Device parity passed |
| Storage breakdown | Pure aggregation math | Device parity passed |
| Large-file metadata | Filtering/selection logic | Device parity passed |
| Foreign cache analysis | Rust-side filtering/aggregation over Kotlin-provided package stats | Device empty-result parity passed; positive-result coverage remains desirable |
| Unused app selection | Rust-side filtering over Kotlin-provided UsageStats metadata | Production result consumption implemented; physical-device parity/consumption validation pending |
| Duplicate acquisition | Rust snapshot owns typed section status and verified groups; Kotlin remains acquisition/fallback authority | Real MediaStore scan, candidate parity, full content parity, Rust publication source, and COMPLETE acquisition status confirmed on device |
| Battery estimator | Fuel-gauge estimator mirror | Unavailable on tested device as expected; do not lower validity thresholds without evidence |
| Battery percentage trend | Rust trend estimator and persisted history replay | Device parity passed; available trend and confidence reached 1000 permille |
| Full Analysis run lifecycle | One ordered six-stage lifecycle, cancellation and progress | Device run completed all six stages |
| App-facing analysis data model | Owned, Android-independent Rust representation of all six Analysis sections | Host unit tests and Clippy passed |
| Analysis presentation and list projection | Renderer-neutral metadata and validated searchable list indices consumed by Compose | JNI parity, lease retention, production Rust-backed search/sort, visible-row projections, and post-deletion projection confirmed on device |
| Snapshot registry | Opaque handles, per-snapshot locking, update/read/replace/destroy | Host unit tests and Clippy passed |
| Snapshot JNI transfer/readback | Deep-copy transfer and versioned readback with Kotlin field-by-field comparison | Device round-trip passed: six sections, 141 records, readback matched |

Recent device evidence for the incremental snapshot milestone:

```text
Large-file metadata parity PASSED: input=83, selected=83
Large-file acquisition: status=COMPLETE, rows=83, failedItems=0
Analysis run lifecycle PASSED: stages=6
Analysis snapshot incremental round-trip PASSED: sections=6, records=141,
    fullyComplete=1, readback=matched
Analysis list projection parity PASSED: comparisons=24, sortModes=4,
    queries=6, snapshot=shared
```

The exact record count is device/data dependent; 141 is the count in that
validation run, not a fixed expected value.

### Current Analysis data boundary

The app-facing Rust model is in `src/analysis_data_snapshot.rs`:

- `AnalysisFile`: opaque URI string, name, path, size, media flag, location,
  modified timestamp.
- `AnalysisDuplicateGroup`: original group fingerprint, size, wasted bytes,
  and complete file records (not intermediate scan indices).
- `UnusedAppsData`: app rows plus history sufficiency metadata.
- `AnalysisPermissions`: all-files and usage-access state.
- `AnalysisDataSnapshot`: generation timestamp and six typed sections:
  cache, large files, downloads, duplicates, unused apps, and foreign caches.

The older `AnalysisSnapshot` in `src/analysis_snapshot.rs` is a
pipeline-oriented model. It is not the Analysis screen's UI data model because
its duplicate verification representation uses intermediate indices.

### Validated: incremental snapshot population

The incremental implementation creates one Rust snapshot handle at the start
of the full Analysis run. For each stage, the Android/Kotlin acquisition runs
first, then its completed data is copied into Rust, and only after that does
the Rust run lifecycle mark the stage complete:

1. Own cache
2. Large files
3. Downloads
4. Duplicate groups
5. Unused apps
6. Foreign caches

This ordering means a completed lifecycle stage also has a corresponding
snapshot commit attempt. The snapshot writer is diagnostic/best-effort:
conversion or JNI write exceptions are logged and do not replace or interrupt
the Kotlin result. The same handle is read back and compared with the completed
Kotlin `AnalysisResult` at the end, then destroyed with the run.

The Kotlin integration also guards snapshot creation, permission transfer,
section writes, final readback, and snapshot cleanup so diagnostic failures do
not become production scan failures. The registry now has a host test that
commits all six sections sequentially and verifies that earlier sections remain
available as later sections are added.

This milestone is validated on the physical Android device: all six sections
were committed incrementally and the final readback matched the Kotlin result.
The six-section lifecycle, snapshot transfer, and readback are complete; the
snapshot remains diagnostic/best-effort and Kotlin remains the acquisition
and record-ownership authority.

## 4. Analysis run lifecycle

The six-stage run lifecycle is separate from the existing duplicate verification
session lifecycle. It models the entire Analysis screen scan and enforces stage
ordering:

```text
Own cache -> Large files -> Downloads -> Duplicates
          -> Unused apps -> Foreign caches -> Completed
```

Cancellation is forwarded from the Kotlin coroutine to Rust. An in-flight
synchronous Android query may finish, but the next stage boundary observes
cancellation and does not continue the run. Kotlin continues to own the actual
Android queries.

## 5. Section outcomes and partial failures

The Rust section model distinguishes:

| Status | Meaning |
|---|---|
| NotRun | No result has been committed |
| Complete | Query completed, including a valid empty result |
| Partial | Usable data exists, but some items failed; failed-item count is retained |
| PermissionDenied | Required permission is unavailable |
| Unsupported | Required platform capability is unavailable |
| Failed | Section failed; optional partial data may be retained |

A successful empty collection is not the same as a missing or failed result.

Acquisition outcomes are now explicit for own cache, large files, downloads,
foreign caches, unused apps, and duplicates. The unused-app adapter reports
permission denial, top-level query/enumeration failures, and row-level partial
failures separately. Its final status log is emitted by the Analysis stage
immediately after the tracked acquisition returns, rather than from inside the
finder, so it remains visible at the stage boundary.
A successful empty UsageStats or installed-app result remains Complete,
including Android's null UsageStats response when no aggregate data is
available. Provider exceptions are not silently converted to empty success.
Usage Stats permission denial is distinct from a successful query that returns
no app usage records. Launcher-query and label failures are counted as partial
row failures rather than being misreported as apps without launcher entries.

Duplicate acquisition now distinguishes successful empty scans, partial scans,
permission denial, and top-level failure. MediaStore volume enumeration,
null cursors, required-column failures, cursor/row exceptions, bounded zero-size
resolution failures, and Kotlin content-verification failures contribute to the
typed outcome. A successful query with some failed rows retains its groups as
PARTIAL. If no volume query succeeds, permission-only failures map to
PERMISSION_DENIED and other top-level failures map to FAILED.

The Rust content verifier remains diagnostic and parity-gated. Its
descriptor-open/read failures do not mark the duplicate section incomplete when
the authoritative Kotlin verification fallback succeeds. Kotlin content
verification records files that cannot be fingerprinted or fully hashed, and
filesystem hashing falls back to the content URI before declaring a
verification failure. The Rust verifier records open/read/seek failures per
file, continues processing other candidates, and marks the overall result
incomplete; Kotlin rejects the entire native result unless the status is OK,
the failure count is zero, and exact group parity passes.

## 6. Migration roadmap

### Phase A: portable Rust core

- [x] Establish Rust crate and Android native build integration.
- [x] Port and parity-check duplicate candidate and verification logic.
- [x] Port aggregation/filtering/sorting helpers for several Analysis sections.
- [x] Add host tests, parity fixtures, benchmarks, and Clippy gates.
- [x] Keep Android framework access outside portable Rust modules.

### Phase B: native run coordination and app-facing state

- [x] Add the full six-stage Analysis run lifecycle.
- [x] Expose run creation, stage transitions, cancellation, progress and destroy
      through JNI.
- [x] Add a framework-independent, app-facing Rust Analysis data model.
- [x] Add an opaque-handle snapshot registry with locked updates.
- [x] Add JNI snapshot transfer, summary and versioned readback.
- [x] Validate a full transfer/readback round-trip on the physical Android device.
- [x] Validate incremental per-stage snapshot population on the physical
      device: six sections committed and readback matched (141 records in the
      latest run).
- [x] Add explicit section outcomes for own cache, large files, downloads,
      foreign caches, unused apps, and duplicate acquisition.
- [x] Validate typed duplicate acquisition with host tests, Android build, and
      real-device logs; confirm the unused-app outcome log at the stage boundary.
- [x] Confirm the Compose-independent Rust presentation and list projection host tests and Clippy on the clean worktree.
- [x] Validate the diagnostic JNI Kotlin-versus-Rust list projection comparison on the physical device; 24 comparisons passed across four sort modes and six queries, using one shared snapshot. Kotlin remains the renderer.
- [x] Consume validated Rust section availability in Compose while preserving Kotlin record ownership and the null-model fallback.
- [x] Expose Rust aggregate availability/completion/record-count metadata through AnalysisResult while preserving explicit fallback semantics.
- [x] Validate aggregate consumption with host formatting/tests/Clippy, Android build, and physical-device logs.
- [ ] Remove duplicate Kotlin result ownership only after record parity and
      rollback coverage are complete; Kotlin still owns the Android-facing
      records and authoritative acquisition/fallback.

### Phase B remaining work

- [x] Retain a managed native snapshot lease across Analysis result caching,
      search/sort updates, deletion, and cache replacement/invalidation paths.
- [x] Consume Rust-backed full-list and visible-row projections for large
      files, duplicate groups, duplicate cleanup candidates, and unused apps.
- [x] Consume Rust duplicate summary aggregates and post-deletion snapshot
      pruning after Kotlin's Android deletion operation succeeds.
- [x] Show the exact duplicate cleanup candidate files in the confirmation UI;
      the preview and deletion use the same candidate collection.
- [x] Validate real MediaStore duplicate fixtures, including identical small
      files, large-file full-hash verification, and different-content rejection.
- [x] Propagate coroutine cancellation through the Kotlin/JNI verifier path;
      host cancellation tests and existing Android cancellation instrumentation
      passed.
- [x] Add and run Android descriptor-open failure instrumentation; host tests
      cover open failures, short reads, full-hash open failures, and full-hash
      short reads. Connected Android instrumentation passed.
- [x] Add Android full-hash failure injection coverage and validate the
      incomplete native result is rejected while Kotlin fallback remains safe.
      The physical SM-G988B (Android 13) completed all six connected
      instrumentation tests after a successful Rust-enabled Android build.
      Coverage injects failure on the second descriptor open for a 300 KB
      MediaStore duplicate, exercises production acquisition, and asserts
      Kotlin preserves the duplicate group; the incomplete-result acceptance
      gate also has a direct instrumentation assertion.
- [ ] Switch duplicate verification to Rust-first publication with Kotlin
      verification only as a rollback/fallback path. Before removing Kotlin
      from the successful hot path, add a successful Rust-publication test
      with exact record parity, a forced native rejection/fallback test, and
      verify error, cancellation, and partial-acquisition behavior. Keep the
      Kotlin verifier available until all rollback tests pass.

### Phase C: Rust-owned application state

- [ ] Expand Rust state beyond Analysis to the other app domains.
- [ ] Define typed commands/events and state transitions independent of UI.
- [ ] Make persistence and cache invalidation boundaries explicit.
- [ ] Add versioned state snapshots and migration tests.
- [ ] Define deterministic error, cancellation, and recovery behavior.
- [ ] Keep Android-specific data acquisition behind narrow platform traits/adapters.

### Phase D: Rust UI rendering

- [ ] Evaluate Android-capable Rust UI renderers independently; do not assume
      desktop support implies production-ready Android support.
- [ ] Prototype one representative screen on the physical device.
- [ ] Validate accessibility, touch input, keyboard/IME, navigation, lifecycle,
      GPU compatibility, memory, frame pacing, and maintenance cost.
- [ ] Keep UI view models and state independent of Compose during the transition.
- [ ] Migrate screens incrementally only if the prototype demonstrates a
      measurable architectural or product benefit.
- [ ] Retain a stable Android platform adapter for permissions, intents,
      notifications, system pickers, and other framework-owned behavior.

### Phase E: reduce Kotlin to platform integration

- [ ] Move remaining portable application logic to Rust.
- [ ] Narrow Kotlin to Android framework adapters and lifecycle glue.
- [ ] Remove legacy Kotlin logic only after equivalent Rust behavior is validated.
- [ ] Run full regression, device, performance, memory, and cancellation testing.

## 7. Validation commands

Run on the Windows development machine:

```powershell
cd E:\OhShootCleaner-upstream-upstream\rust
cargo fmt --all -- --check
cargo test --all-targets
cargo clippy --all-targets -- -D warnings

cd E:\OhShootCleaner
.\gradlew.bat :app:assembleDebug -PbuildRustAndroid=true
adb install -r .\app\build\outputs\apk\debug\app-debug.apk

# Run descriptor-failure and cancellation instrumentation tests
.\gradlew.bat :app:connectedDebugAndroidTest -PbuildRustAndroid=true
```

After launching the app and completing a full Analysis scan:

```powershell
adb logcat -d -v time -s RustNativeBridge | Select-String "Unused-app acquisition|Unused-app aggregation parity|Analysis snapshot|Analysis run lifecycle|Analysis list projection|Native verification file failure|Native content verification incomplete|Native verification I/O detail"
```

For the incremental milestone, expected log sequence includes:

```text
Analysis snapshot created: handle=...
Analysis snapshot section committed: section=own_cache
Analysis run stage completed: stage=1, completed=1/6, status=1
Analysis snapshot section committed: section=large_files
Analysis run stage completed: stage=2, completed=2/6, status=1
Analysis snapshot section committed: section=downloads
Analysis run stage completed: stage=3, completed=3/6, status=1
Analysis snapshot section committed: section=duplicates
Analysis run stage completed: stage=4, completed=4/6, status=1
Duplicate acquisition: status=COMPLETE, groups=..., failedItems=0
Unused-app aggregation parity PASSED: installed=..., entries=..., thresholdDays=60, consumed=1
Analysis snapshot section committed: section=unused_apps
Analysis run stage completed: stage=5, completed=5/6, status=1
Unused-app acquisition: status=COMPLETE, entries=..., failedItems=0
Analysis snapshot section committed: section=foreign_caches
Analysis run stage completed: stage=6, completed=6/6, status=1
Analysis run lifecycle PASSED: stages=6
Analysis snapshot incremental round-trip PASSED: sections=6, records=..., fullyComplete=1, readback=matched
Analysis list projection parity PASSED: comparisons=..., sortModes=4, queries=..., snapshot=shared
Analysis presentation JNI parity PASSED: sections=6, snapshot=shared, consumed=1, projectionLease=true, availableSections=..., fullyComplete=..., records=...
```

The record count depends on device contents. If a section write or final parity
check fails, capture the complete `RustNativeBridge` log and the build output.
A missing success line is not a pass.

## 8. Working rules for future migration changes

1. Inspect the exact current source before editing; do not assume a prior local
   checkout matches the remote branch.
2. Keep Kotlin production behavior authoritative until the relevant Rust path
   has host tests, parity tests, failure-path coverage, and device validation.
3. Do not move Android framework objects into the Rust core. Pass owned,
   validated primitive/string/record data or narrow platform callbacks.
4. Preserve exact Kotlin behavior, ordering, overflow semantics, empty-result
   behavior, and error handling unless a deliberate behavior change is separately
   specified and tested.
5. Keep UI-facing models and application state independent of Compose so a
   future Rust renderer can replace the current renderer without rewriting the
   domain model.
6. Treat commits as implementation checkpoints, not proof of runtime success.
7. Do not apply local Git stashes or discard local/untracked work without
   inspecting it and obtaining explicit approval.

## 9. Current checkpoint

- Last user-confirmed device validation before the incremental change:
  snapshot round-trip passed, six sections, 140 records, readback matched.
- Incremental snapshot writers commit before each Rust lifecycle stage is
  marked complete. Six-section device round-trip passed with 141 records.
- Typed outcomes are implemented for all six sections. The unused-app parity
  result passed on device (452 installed apps, 56 entries), but its explicit
  acquisition-status line was absent from that run. Logging has been moved to
  the Analysis stage boundary and needs a fresh device confirmation.
- Duplicate typed acquisition and JNI status transfer are committed but await
  host tests, Clippy, Android build, and real-device validation.
- Kotlin remains the production source of Analysis file/app records and Compose
  rendering. For a fresh scan, a fully validated Rust presentation model is
  attached to `AnalysisResult`; Compose consumes its usable-section availability
  metadata (complete and partial outcomes remain visible, unavailable outcomes
  are hidden), and the permission flags come from Rust. The in-memory result
  cache retains the model with its records.
- If native support or parity is unavailable, the presentation model stays
  null and the existing Kotlin-derived UI remains active.
- Rust presentation transfer and production consumption were confirmed on the
  physical device, including the availability-driven rendering change. The user
  confirmed host formatting/tests/Clippy passed and the device log reported
  six sections, 141 records, 24/24 list comparisons, and `consumed=1`.
- Rust aggregate availability/completion/record-count accessors are
  attached to `AnalysisResult`. The user confirmed the updated device log:
  six available sections, `fullyComplete=true`, and 141 records.
- The synchronized snapshot lease is retained only when both the list-projection
  parity suite and presentation parity succeed. It follows the cached
  `AnalysisResult` and is closed on cache expiry, scope change, replacement, or
  explicit invalidation. The user confirmed `projectionLease=true`, production
  Rust-backed search/sort, visible large-file and duplicate rows, duplicate
  cleanup candidate projection, and post-deletion snapshot pruning on device.
  Cache expiry/scope replacement and deliberate Kotlin fallback remain separate
  lifecycle tests.


## Typed section acquisition outcomes

The Android adapter now defines `AnalysisAcquisition<T>` and
`AnalysisSectionStatus` in `AnalysisAcquisition.kt`. A successful empty
collection is represented by `COMPLETE` with an empty data value; it is not
equivalent to a missing permission or a failed query.

The first instrumented section is foreign-cache analysis:

- Android versions below API 26 produce `UNSUPPORTED`.
- Missing Usage Access produces `PERMISSION_DENIED`.
- Successful StorageStats enumeration with no per-package failures produces
  `COMPLETE`, including a valid empty result.
- Unavailable per-package StorageStats or an unresolvable qualifying label
  increments the failed-item count. Available rows are retained and the
  outcome becomes `PARTIAL`.
- The existing `foreignCaches()` list-returning API remains as a compatibility
  wrapper for existing callers. The Analysis pipeline uses the typed method.

The typed status and failed-item count are transferred through the existing
snapshot JNI setter. Readback parity now checks the actual foreign-cache
outcome, and snapshot summary validation accepts a partial or unavailable
foreign-cache section while retaining the other five completed sections.
Kotlin remains the production authority.

This is an initial vertical slice, not yet full six-section instrumentation.
Own cache, large files, downloads, duplicates and unused apps still require
their own acquisition outcome tracking. Package enumeration or setup failures
outside the per-package loop also remain follow-up work.


## Snapshot parity correction

The Kotlin summary validator counts exactly the six independently available sections: own cache, large files, downloads, duplicates, unused apps, and foreign caches. Do not add a separate unconditional section to the expected count. The Rust snapshot summary reports the same six-section count; a fully available snapshot must report `availableSections=6`, not 7.


## Analysis presentation projection checkpoint

`src/analysis_presentation.rs` adds a pure projection from
`AnalysisDataSnapshot` to renderer-neutral presentation metadata. It fixes the snapshot-contract order as own cache, large files, downloads,
duplicates, unused apps, and foreign caches. This is not the current Compose
screen's visual order, which is own cache, foreign caches, duplicates, large
files, downloads, and unused apps. Each section exposes its typed outcome, data presence,
availability, failed-item count, and display-record count. The model also
carries the generation timestamp, permission flags, available-section count,
and full-completion flag.

The projection does not clone or reformat the underlying records, invoke
Android APIs, or depend on Compose/JNI. Kotlin remains responsible for
acquisition and rendering. `src/analysis_list_projection.rs` adds a second pure projection that returns
indices into the immutable snapshot rather than cloning records. It mirrors the
current Kotlin rules for case-insensitive search, all four sort modes, positive
size and URI duplicate sanitization, keeper preservation during duplicate
search, the 60-day unused-app cutoff, and the current visible row limits
(30 large files, 10 duplicate groups with four files each, and 15 unused apps).
When Usage Stats history is insufficient, the visible unused-app indices are
empty because Compose displays the history warning instead of app rows. The
projection accepts a captured `now_ms` for deterministic age filtering.

A diagnostic JNI projection reads from the same registered snapshot
handle. Kotlin independently calculates expected indices from the authoritative
AnalysisResult and compares the large-file, duplicate, unused-app,
visible-unused-app, and foreign-cache lists. The scan runs four sort modes
against deterministic empty, matching, case-variant, no-match, and
data-derived queries. Duplicate wasted-byte sorting is computed from the
post-sanitization, post-search file count, matching Kotlin's computed
DuplicateGroup.wastedBytes property.

The JNI wire format is versioned and returns indices only; it does not copy
records back to Kotlin. Projection reads hold the registry's per-snapshot lock
without cloning the full snapshot, and the Kotlin readback is reused across the
query/sort matrix. When both the list-projection suite and presentation parity
pass, Kotlin transfers snapshot ownership to a synchronized lease attached to
AnalysisResult. The lease serializes projection reads against close. The result
cache releases the previous lease on replacement, expiry, scope change, or
explicit invalidation. If either parity gate fails, the scan keeps the existing
cleanup path and does not retain the native handle. Compose now consumes these indices for Analysis search and sorting through
the retained snapshot lease. The production integration remains subject to a
fresh build and device validation.


## Analysis presentation JNI transfer checkpoint

`nativeProjectAnalysisPresentation` reads the registered snapshot under its per-snapshot lock, invokes the pure Rust `project_analysis_snapshot` function, and returns a versioned `LongArray`. The wire format carries the generation timestamp, permission flags, available-section count, full-completion flag, total record count, and six ordered section descriptors. Each descriptor contains its stable section-kind index, typed status, data-presence and availability flags, failed-item count, and record count. No Android or Compose types cross the boundary, and no underlying records are copied into this metadata transfer.

Kotlin strictly parses the versioned payload and validates field ranges, section count/order, aggregate availability, and completion consistency. A parity check compares every transferred field against the independently parsed readback of the same snapshot.

After the independent snapshot readback confirms every transferred field, the scan attaches the model to `AnalysisResult.presentation`. The existing in-memory result cache therefore retains the metadata with its corresponding records. Compose continues to render the Kotlin-owned file/app records, but uses Rust's `available` flags to decide whether each section has usable results. Complete and partial sections remain visible; not-run, permission-denied, unsupported, and failed sections are hidden rather than rendering unavailable or stale values. The AnalysisResult permission flags are also populated from the validated Rust model. Its renderer-neutral aggregate accessors expose Rust's available-section count and full-completion state as nullable values (null means the legacy Kotlin fallback has no typed outcome metadata), and expose the total record count from Rust when validated or calculate the equivalent count from Kotlin-owned records in fallback mode. The successful-consumption log reports all three aggregate values. This avoids presenting fabricated zero-valued results when a section was denied, unsupported, or failed without data.

If Rust is disabled, snapshot creation/readback fails, or presentation parity does not pass, `presentation` remains null and the existing Kotlin rendering and permission values remain the fallback. No record payloads or Compose types cross JNI. This presentation-only checkpoint did not move filtering, sorting, or deletion behavior; those are covered by the later list-projection and deletion-projection checkpoints below.

The JNI transfer, availability-driven rendering, and Rust aggregate accessors passed on the physical device. The user confirmed six available sections, `fullyComplete=true`, 141 records, 24/24 list comparisons, and `consumed=1`.

```text
Analysis presentation JNI parity PASSED: sections=6, snapshot=shared, consumed=1
```


## Rust-backed Analysis list rendering checkpoint

Compose now requests the retained snapshot's Rust list projection for the active
search query and sort mode on `Dispatchers.Default`. The projection returns
indices only; Kotlin maps those indices back to its existing `BigFile`,
`DuplicateGroup`, `UnusedApp`, and `ForeignCacheInfo` records. The same
projected lists feed no-match detection, duplicate summaries/deletion selection,
and visible rows, so the UI does not mix Rust-filtered rows with Kotlin-filtered
summary state. Unused-app search matches and the separately age-filtered visible
rows remain distinct, and the 60-day cutoff uses one captured timestamp for
both projection and displayed day counts.

The projection also returns duplicate summary aggregates over the complete
search-filtered group list, before the visible row caps: group count, duplicate
file count (all files except each keeper), and total wasted bytes. Wasted bytes
are recomputed from each group's size and its post-sanitization, post-search
file count, then accumulated with signed 64-bit wrapping to match Kotlin
`Long` arithmetic. Kotlin validates these aggregates against the mapped
records before accepting the projection. Compose consumes the Rust aggregates
for the duplicate summary and retains the Kotlin calculation only for fallback.
The JNI list-projection wire format was version 2 when these duplicate aggregates were introduced; it is now version 3 and also carries the visible large-file indices.

Large-file projection now carries both the complete search-filtered/sorted
index list and a separate visible index list capped at 30 rows. The complete
list continues to drive no-match detection; Compose renders the Rust-projected
visible list directly. Kotlin validates that the visible indices map to the
same first 30 entries of the full sorted list, and uses its existing
`take(30)` implementation only when the native projection falls back. This
keeps the UI cap in the Rust projection without truncating data needed by
other operations. The JNI list-projection wire format is version 3.

Duplicate projection now also carries a separate visible-row projection:
the first 10 groups from the complete sorted/search-filtered duplicate list,
with each group's first four sanitized file indices. The complete duplicate
groups and their summary aggregates remain unchanged for no-match detection,
summary display, and deletion selection. Kotlin validates each visible group
against the corresponding full group before accepting the projection, and
Compose renders those visible groups directly. The Kotlin fallback retains
the existing group/file caps. The JNI list-projection wire format is version 4.

Duplicate cleanup now receives a separate Rust projection of every file after
the first sanitized keeper in each complete search-filtered duplicate group.
This candidate list is independent of the visible 10-group/four-file caps.
Kotlin compares the native group and file indices against an independent
keeper-preserving projection, maps the validated indices to its existing
Android file records, and passes those candidates to the existing deletion
confirmation and Android deletion adapter. If the projection is unavailable or
fails validation, confirmation retains the previous Kotlin sanitization and
keeper-selection path. Rust does not perform MediaStore deletion or URI access.
The JNI list-projection wire format is version 5.

### Rust-backed post-deletion Analysis state

After the existing Kotlin deletion flow determines the URI set to remove from
the displayed Analysis result, the retained snapshot lease calls
`nativePruneAnalysisSnapshot`. Rust applies that URI set to the registered
snapshot, removing matching large-file records and duplicate-group files,
dropping duplicate groups with fewer than two remaining files, and recalculating
their wasted-byte metadata, and returns the updated aggregate record count. It also
returns indices into the pre-update snapshot so Kotlin can map the result back
to its existing `BigFile` and `DuplicateGroup` objects without transferring
Android objects through JNI. The Kotlin `AnalysisResult` aggregate is updated
from this validated count, with an equivalent calculated fallback.

Kotlin independently computes the expected post-deletion lists and compares
them with the Rust index mapping before consuming it. A JNI failure, malformed
index, or parity mismatch retires the native lease and uses the existing Kotlin
pruning path. The updated result is also written back to
`AnalysisResultCache`, keeping its Kotlin records aligned with the mutated
native snapshot for subsequent list projections and deletion operations. The
snapshot lease blocks new list projections during the short interval between
the native update and the Kotlin result/cache commit, then resumes them after
both representations are aligned.

Rust does not resolve content URIs, open descriptors, calculate actual freed
bytes, issue MediaStore delete requests, or perform file deletion. This preserves
the existing Analysis flow's URI-pruning semantics; reporting only successfully
deleted URIs is a separate Android deletion-result concern. Those
platform operations remain in Kotlin. The new Rust unit tests cover large-file
removal, duplicate-group retention/removal, original-index mapping, and
wasted-byte recalculation. The user confirmed the device deletion path: one URI deleted, Rust post-deletion projection parity passed, 78 large-file rows and one duplicate group remained, and subsequent live list projection still reported `source=RUST`.


Every index is range-checked before the Rust result is accepted. A closed lease,
JNI failure, or invalid projection falls back to the existing Kotlin filtering,
sanitization, and sorting path. The native lease serializes projection with
cache-driven close. This does not transfer Android objects or MediaStore operations to Rust. Kotlin
continues to own Android-facing records, URI access, deletion execution, and
Compose rendering; Rust owns the registered Analysis data snapshot and the
post-deletion state projection described below.

A rate-limited source diagnostic distinguishes the live production path from
fallback. The first successful Rust projection for a given AnalysisResult logs
`Analysis live list projection source: source=RUST`. If the result uses the
Kotlin fallback, the first fallback logs `source=KOTLIN` with a reason:
`snapshot_lease_unavailable`, `native_projection_unavailable`,
`native_projection_exception`, or `invalid_projection_indices`. Repeated
search and sort changes using the same source do not emit additional messages.
A source transition can emit the other source once for that same result.

The user confirmed the first live production projection on the physical
device with `Analysis live list projection source: source=RUST`. That confirms
the lease, JNI request, and index-to-record mapping work for the initial query.
Search/sort interaction and post-deletion projection were subsequently confirmed
on the physical device, with the live projection continuing to report `source=RUST`.
Cache expiry/scope replacement and deliberate Kotlin fallback validation remain
outstanding. The duplicate-summary, visible-large-file, visible-duplicate-row,
and cleanup-candidate projections were device-confirmed through the 24-comparison
parity suite. The post-deletion state projection was also confirmed: the device
reported one deleted URI, 78 remaining large-file rows, one remaining duplicate
group, and subsequent live Rust list projection.

### Duplicate cleanup confirmation transparency

The duplicate cleanup confirmation dialog now renders the exact candidate file
list stored in the confirmation model. The same `toDelete` collection supplies
both the visible filenames/sizes and the deletion adapter, so the preview cannot
silently diverge from the selected cleanup targets. The list is vertically
scrollable for large candidate sets and includes each file's location when
available. The existing keeper selection, expected reclaimed-byte summary,
and Kotlin MediaStore deletion flow are unchanged. Rust continues to supply
validated candidate indices; Kotlin maps them to Android-facing file records
before constructing the confirmation model.


## Rust-backed Downloads aggregation

The Downloads acquisition still queries Android MediaStore in Kotlin and retains
the existing typed outcome/error handling. For complete or partial row data,
Kotlin captures each size and DATE_ADDED value while reading the cursor and
independently calculates the legacy count, byte total, and oldest timestamp.
When every row and the aggregate fit the non-negative, non-overflowing JNI
contract, Rust calculates the same summary. Kotlin consumes the Rust result
only after exact equality with its independent result; a JNI error, invalid
payload, parity mismatch, or unsafe input retains the Kotlin calculation.
Permission, unsupported-version, query-failure, and partial-acquisition
semantics remain Kotlin-owned. Android framework access and MediaStore cursor
handling do not cross JNI.

## Rust-backed foreign-cache aggregation

The Android adapter continues to own Usage Access checks, installed-package
enumeration, StorageStatsManager queries, and application-label resolution.
It builds primitive arrays from that single PackageManager/StorageStats
snapshot. Rust applies the existing self-package exclusion, inclusive cache
threshold, unavailable-stat accounting, label-availability rule, and stable
descending cache-size ordering.

Kotlin independently builds the expected ordered result and compares every
returned package index, label, cache byte value, and unavailable-stat count.
Only an exact match is mapped back to Kotlin's Android-facing
`ForeignCacheInfo` records and consumed by the Analysis acquisition result.
A JNI failure, malformed result, parity mismatch, unsupported input, or
negative StorageStats value retains the Kotlin result. Permission-denied and
unsupported-Android outcomes remain handled by the Kotlin adapter; partial
per-package failures retain their existing typed acquisition status.

No Android framework objects or PackageManager/StorageStats operations cross
JNI. Rust owns the validated filtering and ordering result; Kotlin retains the
platform acquisition and the fallback path.

## Rust-backed large-file filtering

Kotlin continues to query the enabled MediaStore collections, resolve
Android-facing file records, and determine host volume classifications.
It independently applies the existing URI deduplication, size threshold,
volume scope, and descending-size ordering to produce the expected indices.
Rust applies the same filter to the primitive snapshot and returns original
indices in stable size-descending order.

Kotlin consumes the Rust-selected records only when the complete returned
index sequence exactly matches its independent expected sequence and every
index is in range. Otherwise, the Kotlin result remains authoritative for
that scan. MediaStore access, permissions, and partial-acquisition handling
remain Kotlin-owned; no Android framework objects cross JNI.


## Rust-backed unused-app selection

Kotlin continues to own the Usage Access check, yearly UsageStats query,
installed-package enumeration, launcher-intent checks, and application-label
resolution. It captures the resulting package flags, launcher/self markers,
and last-used timestamps into primitive arrays for Rust.

Rust applies the existing unused-app eligibility rules: exclude the current
app, system-only packages, packages without launcher icons, invalid or
placeholder timestamps, timestamps too far in the future, and apps that are
not strictly older than the inactivity cutoff. Results are ordered by
last-used timestamp, preserving PackageManager encounter order for ties.

Kotlin independently builds and sorts its expected list. It consumes Rust's
original package indices and timestamps only after the bridge validates the
wire format and Kotlin confirms exact row count, index order, timestamps, and
eligibility. Validated indices are mapped back to the existing Kotlin
package/label records. A JNI failure, malformed result, parity mismatch, or
row-level acquisition failure retains the Kotlin list. Permission and
top-level acquisition outcomes remain Kotlin-owned.

No Android framework objects or PackageManager/UsageStats operations cross
JNI. Rust owns the validated selection and ordering result; Kotlin retains
platform acquisition, labels, typed failure handling, and fallback.


## Rust-backed duplicate content verification

Kotlin continues to enumerate MediaStore volumes, resolve file metadata,
normalize names, and construct candidate groups. Rust independently constructs
the candidate groups and verifies candidate content using detached Android
file descriptors supplied by the Kotlin adapter. Rust performs sampled
fingerprinting and full SHA-256 verification where required; descriptor
opening and ownership transfer remain in Kotlin/JNI.

For the current parity checkpoint, Kotlin also runs its existing verifier.
The complete Rust groups are compared against Kotlin's exact publication
order, including every member index, group order, size, and wasted-byte
metadata. Rust groups are consumed only when that comparison matches exactly,
the Rust status is OK, its failure count is zero, and Kotlin reports no
row-level verification failures. The existing Android-facing BigFile records
are mapped from the validated original indices; no Android objects cross JNI.

### Failure and cancellation contract

The Kotlin descriptor provider opens each MediaStore URI with
ContentResolver, detaches a fresh ParcelFileDescriptor, and transfers ownership
to Rust. Rust adopts each descriptor as an owned file and closes it when the
reader is dropped. It never resolves content URIs itself.

A failed descriptor callback/open, invalid descriptor, read error, short read,
or seek error is recorded against the original file index and verification
stage. Rust continues processing other candidate members/groups so unaffected
groups can still be diagnosed, but the result status is non-OK and the failure
list is non-empty. The Kotlin bridge parses the failure records and treats any
such result as incomplete; it does not publish even the unaffected native
groups. The existing Kotlin verifier remains authoritative for the whole scan.
This all-or-nothing publication rule avoids mixing a partial native result with
a separate fallback result.

Host tests cover descriptor-open failure without aborting other files, short
reads, large-file fingerprint matches followed by full SHA-256, full-hash
open failure, full-hash short read, and cancellation. On 2026-12-23, the user
confirmed `cargo test --all-targets` passed, including all listed benchmark
cases, and `cargo clippy --all-targets -- -D warnings` passed on the clean
worktree. The Android instrumentation
suite now also includes a controlled descriptor-provider failure test using
four temporary cache files in two independent candidate groups. It makes one
descriptor unavailable, checks that the other group can still be verified
internally, and asserts that the overall native result is I/O-failed and
incomplete. The test does not alter user files or MediaStore content.

Coroutine cancellation is rethrown rather than converted into a Kotlin
fallback result. The coroutine cancellation handler requests native session
cancellation; the Rust descriptor reader polls in short intervals so blocked
pipe-like reads can stop cooperatively. Cancellation aborts the verification
stage and discards its in-flight result. The cancellation registration is
disposed before the verification session handle is destroyed.

The device's existing cancellation instrumentation tests cover cancellation
during descriptor acquisition and a blocked pollable descriptor read. The descriptor-open failure instrumentation test has now been run as
part of the connected Android test task; the user confirmed both
`:app:assembleDebug` and `:app:connectedDebugAndroidTest` completed with
`BUILD SUCCESSFUL` on 2026-12-23. Large-file failure behavior is covered by
host tests; the real MediaStore large-file fixture confirmed successful
fingerprint plus full-hash parity, but an Android full-hash failure injection
test has not yet been added.

Host `cargo test --all-targets` (including benchmarks) and
`cargo clippy --all-targets -- -D warnings` were confirmed successful on
2026-12-23. The user then ran `cargo fmt --all` across the Rust crate, followed
by a successful `cargo fmt --all -- --check` and `git diff --check`. The
formatting-only change covered 13 Rust source files and was committed as
`8cef0eb` (`Format Rust sources`) after rebasing onto the latest
`experimental-rust` branch. No functional code changes were intended in that
formatting commit.

Removing duplicate hashing work is still gated on formatting and additional
device coverage, including Android full-hash failure injection. Keep the
Kotlin verifier and all fallback branches until those checks pass and a
separate migration decision is made.

The device log reports the selected publication source:
Duplicate content result source: source=RUST or source=KOTLIN.

Useful failure diagnostics include:
- `Native verification file failure`: the Kotlin bridge parsed a per-file
  failure entry.
- `Native content verification incomplete; retaining Kotlin result`: the
  native result was deliberately rejected.
- `Native verification I/O detail`: Rust logged the failed file index, size,
  fingerprint/full-hash stage, and failure kind on Android.
