# Rust-owned AnalysisResult snapshot

## Purpose

The Analysis screen currently obtains its data through Android APIs in Kotlin.
The native snapshot boundary copies the completed values into an independent,
Android-free Rust data model. This is a migration milestone, not a production
ownership switch: Kotlin remains the authoritative source for the visible
AnalysisResult until parity and device validation are complete.

The implementation is split across:

- `src/analysis_data_snapshot.rs`: app-facing, owned Rust data model.
- `src/analysis_data_snapshot_registry.rs`: opaque-handle registry and
  per-snapshot locked updates.
- `src/analysis_snapshot_jni.rs`: Android-only JNI conversion and validation.
- `app/.../RustNativeBridge.kt`: typed Kotlin declarations and input checks.

The older `AnalysisSnapshot` in `analysis_snapshot.rs` remains the
pipeline-oriented model. It is not the Analysis screen transfer model because
its duplicate-verification records contain indices into an intermediate scan.

## Ownership boundary

Kotlin continues to own:

- MediaStore and filesystem enumeration.
- PackageManager, UsageStatsManager and StorageStatsManager queries.
- Runtime permissions and permission state acquisition.
- Android `Uri` objects and opening content descriptors.
- UI state, caching and publication of `AnalysisResult`.

Rust owns a deep copy of every transferred string, scalar and record. URI values
cross the boundary as opaque strings; Rust does not parse them or attempt to
open them. The file's display path is preserved separately from its URI.
No Compose type is present in the Rust model, so a future renderer can consume
the same application data without making the core depend on Compose.

## Snapshot lifecycle

1. Call `createAnalysisSnapshot(generatedAtMs)`; zero means creation failed.
2. Transfer permission metadata and each of the six sections.
3. Check every setter's returned status. A failed transfer must not be treated
   as a successful snapshot.
4. Call `analysisSnapshotSummary(handle)` to inspect aggregate completeness.
5. Call `destroyAnalysisSnapshot(handle)` when the owner no longer needs it.

The handle is opaque and must not be persisted. The registry returns cloned
snapshots to readers and serializes each mutation under that snapshot's lock.
Destroying a handle prevents subsequent registry lookups.

## Section status values

All six sections use the same status values:

| Value | Meaning | Stored data |
| --- | --- | --- |
| 0 | Not run | None |
| 1 | Complete | Full section value, including an empty collection |
| 2 | Partial | Available value plus failed-item count |
| 3 | Permission denied | None |
| 4 | Unsupported | None |
| 5 | Failed | Optional partial value |

A complete empty list is intentionally different from a not-run section.
Partial and failed sections can retain rows when the caller has valid partial
data. Cache and download setters also accept an explicit section status.

The current Kotlin `AnalysisResult` data class does not carry per-section
availability or failure counts. Therefore the diagnostic
`validateAnalysisResultTransfer` helper currently marks the six returned
sections complete. This reflects the shape of the legacy Kotlin result model,
not proof that every underlying Android query was free of partial provider
failures. A later parity milestone must add explicit section outcomes at the
Kotlin acquisition boundary before using these statuses for user-facing
availability decisions.

## Transfer layouts

### Files

Large-file and duplicate-file records use parallel arrays in this order:

- URI string
- display name
- path
- location
- size in bytes
- media flag (0 or 1)
- modified time in milliseconds since Unix epoch

Every array must have the same length. Negative sizes/timestamps and media flags
outside 0/1 are rejected. The URI and path are stored independently.

### Duplicate groups

Duplicate groups use:

- `hashes`: Kotlin's existing group fingerprint string (for example, the
  `fp:`-prefixed strong candidate key); it is not represented as a SHA-256
  content digest.
- `groupSizes`: group file size.
- `wastedBytes`: Kotlin's existing derived wasted-space value.
- `offsets`: flattened-file boundaries, length = group count + 1.
- The seven file arrays described above, flattened in Kotlin's existing group
  and file order.

Offsets must start at zero, be monotonic, end at the flattened file count, and
each group must contain at least two records. The adapter preserves supplied
group/file order and values rather than recalculating the fingerprint or
wasted-space formula.

### Other sections

- Cache: app bytes/files and external-cache bytes/files.
- Downloads: count, total bytes and oldest timestamp in milliseconds.
- Unused apps: package name, label, last-used timestamp, insufficient-history
  flag and days of history available.
- Foreign caches: package name, label and cache bytes.
- Permissions: all-files access and usage access booleans.

## Summary layout

`analysisSnapshotSummary(handle)` returns six longs:

1. snapshot generation timestamp in milliseconds
2. number of sections with usable data (complete or partial)
3. fully complete flag (1 or 0)
4. total displayable record count
5. all-files-access flag (1 or 0)
6. usage-access flag (1 or 0)

The summary is diagnostic metadata, not a replacement for reading individual
section records. The first transfer milestone intentionally exposes the
summary only; a typed native readback API is a subsequent milestone.

## Status codes

Setter/destroy methods return the existing bridge status values:

- 0: success
- 1: invalid argument or malformed array layout
- 2: invalid/unknown handle
- 6: internal error (including a poisoned registry lock)

A JNI conversion error or a caught native panic returns an error rather than
publishing a partial success.

## Validation plan

Run on the host:

```powershell
cd E:\OhShootCleaner\rust
cargo fmt --all
cargo fmt --all -- --check
cargo test --all-targets
cargo clippy --all-targets -- -D warnings
```

Then build Android native libraries and the debug APK:

```powershell
cd E:\OhShootCleaner
.\gradlew.bat :app:assembleDebug -PbuildRustAndroid=true
```

The current diagnostic hook is called from `scanEverything` after the
Kotlin `AnalysisResult` is assembled. It creates one snapshot, transfers all
six sections and permissions, checks every setter result, compares the native
summary against Kotlin-derived counts, and destroys the handle in a
`finally` block. A successful device run logs
`Analysis snapshot round-trip PASSED` with `readback=matched`. Production UI state continues to use the
Kotlin result during this diagnostic phase.


## Native readback

The summary is diagnostic metadata. The native readback API now returns
all snapshot fields as a versioned `String[]` wire format (version 1). Each
array element is one complete token, so labels, paths, URIs and fingerprints
are not delimiter-escaped or split. The order is fixed:

1. Version, generation timestamp, permission flags.
2. Cache section metadata and its four scalar values when data is present.
3. Large-file section metadata, row count and seven tokens per file.
4. Downloads section metadata and its three scalar values.
5. Duplicate section metadata, then each group's fingerprint, size, wasted
   bytes, file count and seven tokens per file.
6. Unused-app section metadata, history flags, then package/label/timestamp
   triples.
7. Foreign-cache section metadata, then package/label/bytes triples.

Every section begins with status, failed-item count and data-present flag.
The Kotlin decoder rejects unsupported versions, malformed values, invalid
section metadata and trailing tokens. It reconstructs framework-independent
records and compares every field and ordering against the original Kotlin
result before the snapshot handle is destroyed. This remains diagnostic-only;
the visible result and cache continue to be Kotlin-owned.
