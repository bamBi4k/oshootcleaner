package io.github.bambi4k.oshootcleaner

/**
 * Immutable snapshot returned by the native session registry.
 *
 * The native array layout is:
 * [runId, status, stage, completedStages, totalStages,
 *  processedOperations, totalOperations].
 *
 * Status values: 1 running, 2 cancelling, 3 cancelled, 4 completed, 5 failed.
 * Stage values: 0 none, 1 large files, 2 downloads, 3 duplicate candidates,
 * 4 duplicate verification.
 */

internal data class RustAnalysisSectionState(
    val status: Int,
    val failedItems: Long,
    val hasData: Boolean,
)

internal data class RustAnalysisFileSnapshot(
    val uri: String, val name: String, val path: String, val location: String,
    val sizeBytes: Long, val isMedia: Boolean, val modifiedTimeMs: Long,
)

internal data class RustAnalysisDuplicateSnapshot(
    val hash: String, val sizeBytes: Long, val wastedBytes: Long,
    val files: List<RustAnalysisFileSnapshot>,
)

internal data class RustAnalysisUnusedAppSnapshot(
    val packageName: String, val label: String, val lastUsedMs: Long,
)

internal data class RustAnalysisForeignCacheSnapshot(
    val packageName: String, val label: String, val cacheBytes: Long,
)

internal data class RustAnalysisSnapshotReadback(
    val generatedAtMs: Long,
    val hasAllFilesAccess: Boolean,
    val hasUsageAccess: Boolean,
    val cacheState: RustAnalysisSectionState,
    val cache: LongArray?,
    val largeFilesState: RustAnalysisSectionState,
    val largeFiles: List<RustAnalysisFileSnapshot>?,
    val downloadsState: RustAnalysisSectionState,
    val downloads: LongArray?,
    val duplicatesState: RustAnalysisSectionState,
    val duplicates: List<RustAnalysisDuplicateSnapshot>?,
    val unusedAppsState: RustAnalysisSectionState,
    val insufficientHistory: Boolean?,
    val daysOfHistoryAvailable: Int?,
    val unusedApps: List<RustAnalysisUnusedAppSnapshot>?,
    val foreignCachesState: RustAnalysisSectionState,
    val foreignCaches: List<RustAnalysisForeignCacheSnapshot>?,
)

data class RustAnalysisSectionPresentation(
    val kind: Int,
    val status: Int,
    val hasData: Boolean,
    val available: Boolean,
    val failedItems: Long,
    val recordCount: Long,
)

data class RustAnalysisPresentationModel(
    val generatedAtMs: Long,
    val hasAllFilesAccess: Boolean,
    val hasUsageAccess: Boolean,
    val availableSections: Int,
    val fullyComplete: Boolean,
    val recordCount: Long,
    val sections: List<RustAnalysisSectionPresentation>,
)

internal data class RustAnalysisDuplicateGroupProjection(
    val groupIndex: Int,
    val fileIndices: IntArray,
)

internal data class RustAnalysisDeletionProjection(
    val bigFileIndices: IntArray,
    val duplicateGroups: List<RustAnalysisDuplicateGroupProjection>,
    val recordCount: Long,
)


internal data class RustAnalysisListProjection(
    val bigFileIndices: IntArray,
    val visibleBigFileIndices: IntArray,
    val duplicateGroups: List<RustAnalysisDuplicateGroupProjection>,
    val visibleDuplicateGroups: List<RustAnalysisDuplicateGroupProjection>,
    val duplicateDeletionGroups: List<RustAnalysisDuplicateGroupProjection>,
    val duplicateGroupCount: Int,
    val duplicateFileCount: Int,
    val duplicateWastedBytes: Long,
    val unusedAppIndices: IntArray,
    val visibleUnusedAppIndices: IntArray,
    val foreignCacheIndices: IntArray,
    val unusedHistoryInsufficient: Boolean,
    val unusedHistoryDaysAvailable: Int,
)

internal data class RustNativeCandidateGroup(
    val sizeBytes: Long,
    val fileIndices: IntArray,
)

internal data class RustNativeProgress(
    val runId: Long,
    val status: Int,
    val stage: Int,
    val completedStages: Long,
    val totalStages: Long,
    val processedOperations: Long,
    val totalOperations: Long,
)

internal data class RustNativeVerifiedGroup(
    val sizeBytes: Long,
    val wastedBytes: Long,
    val fileIndices: IntArray,
)

internal data class RustNativeVerificationResult(
    val status: Int,
    val processedOperations: Long,
    val totalOperations: Long,
    val groups: List<RustNativeVerifiedGroup>,
    val failureCount: Int,
) {
    val isComplete: Boolean
        get() = status == RustNativeBridge.STATUS_OK && failureCount == 0
}

internal fun interface RustNativeDescriptorProvider {
    /** Returns a freshly detached descriptor, transferring ownership to Rust. */
    fun openDetachedDescriptor(fileIndex: Int): Int
}

/** Rejects incomplete native verification results before they can be considered for publication. */
internal fun acceptedNativeDuplicateGroups(
    result: RustNativeVerificationResult?,
): List<RustNativeVerifiedGroup>? =
    result?.takeIf { it.isComplete }?.groups

/**
 * Native entry point for the Rust shared library.
 *
 * This wrapper exposes opt-in Rust operations. Duplicate verification results
 * are consumed only after complete parity with Kotlin; Kotlin remains fallback.
 */
/**
 * Owns a completed native Analysis snapshot for as long as its result is
 * cached. List projection, deletion updates, and close are serialized so a
 * handle cannot be destroyed while a JNI operation is in progress.
 */
class AnalysisSnapshotLease internal constructor(handle: Long) : AutoCloseable {
    private var ownedHandle: Long = handle
    private var deletionUpdatePending: Boolean = false

    @Synchronized
    internal fun projectLists(
        query: String,
        sortMode: AnalysisSort,
        nowMs: Long,
    ): RustAnalysisListProjection? =
        if (ownedHandle > 0L && !deletionUpdatePending) {
            RustNativeBridge.projectAnalysisLists(ownedHandle, query, sortMode, nowMs)
        } else {
            null
        }

    @Synchronized
    internal fun pruneDeleted(deletedUris: Set<String>): RustAnalysisDeletionProjection? {
        if (ownedHandle <= 0L || deletionUpdatePending) return null
        deletionUpdatePending = true
        return RustNativeBridge.pruneAnalysisSnapshot(ownedHandle, deletedUris.toTypedArray())
    }

    @Synchronized
    internal fun finishDeletionUpdate() {
        deletionUpdatePending = false
    }

    @Synchronized
    override fun close() {
        val handle = ownedHandle
        ownedHandle = 0L
        deletionUpdatePending = false
        if (handle > 0L) RustNativeBridge.destroyAnalysisSnapshot(handle)
    }
}

internal object RustNativeBridge {

    fun retainAnalysisSnapshot(handle: Long): AnalysisSnapshotLease? =
        if (handle > 0L) AnalysisSnapshotLease(handle) else null
    const val EXPECTED_BRIDGE_VERSION = 1

    const val STATUS_OK = 0
    const val STATUS_INVALID_ARGUMENT = 1
    const val STATUS_INVALID_HANDLE = 2
    const val STATUS_INVALID_STATE = 3
    const val STATUS_CANCELLED = 4
    const val STATUS_IO_FAILURE = 5
    const val STATUS_INTERNAL_ERROR = 6

    private const val PROGRESS_FIELD_COUNT = 7

    init {
        System.loadLibrary("ohshootcleaner_core")
    }

    external fun nativeBridgeVersion(): Int
    private external fun nativeCreateAnalysisRun(): Long
    private external fun nativeBeginAnalysisStage(handle: Long, stage: Int): Int
    private external fun nativeCompleteAnalysisStage(handle: Long, stage: Int): Int
    private external fun nativeFinishAnalysisRun(handle: Long): Int
    private external fun nativeFailAnalysisRun(handle: Long): Int
    private external fun nativeCancelAnalysisRun(handle: Long): Int
    private external fun nativeAnalysisRunProgress(handle: Long): LongArray?
    private external fun nativeDestroyAnalysisRun(handle: Long): Int

    // App-facing Rust-owned AnalysisResult snapshot transfer.
    private external fun nativeCreateAnalysisSnapshot(generatedAtMs: Long): Long
    private external fun nativeDestroyAnalysisSnapshot(handle: Long): Int
    private external fun nativeSetAnalysisSnapshotPermissions(
        handle: Long, hasAllFilesAccess: Boolean, hasUsageAccess: Boolean,
    ): Int
    private external fun nativeSetAnalysisSnapshotCache(
        handle: Long, appBytes: Long, appFiles: Int, externalBytes: Long, externalFiles: Int,
        sectionStatus: Int, failedItems: Long,
    ): Int
    private external fun nativeSetAnalysisSnapshotDownloads(
        handle: Long, count: Long, totalBytes: Long, oldestTimestampMs: Long,
        hasData: Boolean, sectionStatus: Int, failedItems: Long,
    ): Int
    private external fun nativeSetAnalysisSnapshotLargeFiles(
        handle: Long, uris: Array<String>, names: Array<String>, paths: Array<String>,
        locations: Array<String>, sizes: LongArray, media: IntArray, modifiedTimes: LongArray,
        hasData: Boolean, sectionStatus: Int, failedItems: Long,
    ): Int
    private external fun nativeSetAnalysisSnapshotDuplicates(
        handle: Long, hashes: Array<String>, groupSizes: LongArray, wastedBytes: LongArray,
        offsets: IntArray, uris: Array<String>, names: Array<String>, paths: Array<String>,
        locations: Array<String>, fileSizes: LongArray, media: IntArray, modifiedTimes: LongArray,
        hasData: Boolean, sectionStatus: Int, failedItems: Long,
    ): Int
    private external fun nativeSetAnalysisSnapshotUnusedApps(
        handle: Long, packages: Array<String>, labels: Array<String>, lastUsedMs: LongArray,
        insufficientHistory: Boolean, daysAvailable: Int, hasData: Boolean,
        sectionStatus: Int, failedItems: Long,
    ): Int
    private external fun nativeSetAnalysisSnapshotForeignCaches(
        handle: Long, packages: Array<String>, labels: Array<String>, cacheBytes: LongArray,
        sectionStatus: Int, failedItems: Long,
    ): Int
    private external fun nativeAnalysisSnapshotSummary(handle: Long): LongArray?
    private external fun nativeReadAnalysisSnapshot(handle: Long): Array<String>?
    private external fun nativeProjectAnalysisLists(
        handle: Long, query: String, sortMode: Int, nowMs: Long,
    ): LongArray?
    private external fun nativePruneAnalysisSnapshot(
        handle: Long, deletedUris: Array<String>,
    ): LongArray?
    private external fun nativeProjectAnalysisPresentation(handle: Long): LongArray?

    private external fun nativeCreateSession(): Long
    private external fun nativeCreateVerificationSession(): Long
    private external fun nativeVerifyDuplicateCandidates(
        handle: Long,
        sizes: LongArray,
        encodedCandidates: LongArray,
        descriptorProvider: RustNativeDescriptorProvider,
    ): LongArray?
    private external fun nativeCancelSession(handle: Long): Int
    private external fun nativeSessionProgress(handle: Long): LongArray?
    private external fun nativeDestroySession(handle: Long): Int
    private external fun nativeFingerprintDetachedDescriptor(
        fd: Int,
        expectedSize: Long,
    ): String?
    private external fun nativeBuildDuplicateCandidates(
        canonicalKeys: Array<String>,
        displayNames: Array<String>,
        locations: Array<String>,
        sizes: LongArray,
        modifiedTimes: LongArray,
        minimumSizeBytes: Long,
    ): LongArray?
    private external fun nativeFilterLargeFiles(
        uris: Array<String>,
        locations: Array<String>,
        sizes: LongArray,
        volumeCodes: IntArray,
        thresholdBytes: Long,
        includeInternal: Boolean,
        includeSdCard: Boolean,
    ): LongArray?
    private external fun nativeSummarizeDownloads(
        sizes: LongArray,
        timestampsMs: LongArray,
    ): LongArray?
    private external fun nativeCalculateStorageBreakdown(
        totalUsedBytes: Long,
        appsBytes: Long,
        cacheBytes: Long,
        mediaBytes: Long,
        downloadsBytes: Long,
        hasUsageAccess: Boolean,
        hasMediaAccess: Boolean,
    ): LongArray?
    private external fun nativeBuildAppInventory(
        packageNames: Array<String>,
        labels: Array<String>,
        flags: IntArray,
        hasLauncher: IntArray,
        isSelf: IntArray,
        statsAvailable: IntArray,
        appBytes: LongArray,
        dataBytes: LongArray,
        cacheBytes: LongArray,
    ): LongArray?
    private external fun nativeFindForeignCaches(
        packageNames: Array<String>,
        labels: Array<String>,
        cacheBytes: LongArray,
        isSelf: IntArray,
        labelAvailable: IntArray,
        availabilityCode: Int,
        minCacheBytes: Long,
    ): LongArray?
    private external fun nativeFindUnusedApps(
        packageNames: Array<String>,
        flags: IntArray,
        hasLauncher: IntArray,
        isSelf: IntArray,
        lastUsedMs: LongArray,
        nowMs: Long,
        thresholdDays: Int,
    ): LongArray?

    private external fun nativeEstimateBatteryTrend(
        batteryPercent: Int,
        isCharging: Int,
        timestampMs: Long,
    ): LongArray?

    private external fun nativeEstimateBattery(
        batteryPercent: Int,
        chargeCounterUah: Long,
        currentNowUa: Int,
        isCharging: Int,
        timestampMs: Long,
        lastFullChargeMs: Long,
    ): LongArray?

    /**
     * Builds an app inventory from a completed Kotlin PackageManager /
     * StorageStatsManager snapshot. Each output row is encoded as
     * [originalIndex, totalBytes, appBytes, dataBytes, cacheBytes, isUserApp].
     */
    fun buildAppInventory(
        packageNames: Array<String>,
        labels: Array<String>,
        flags: IntArray,
        hasLauncher: IntArray,
        isSelf: IntArray,
        statsAvailable: IntArray,
        appBytes: LongArray,
        dataBytes: LongArray,
        cacheBytes: LongArray,
    ): LongArray? {
        val count = packageNames.size
        if (
            labels.size != count ||
            flags.size != count ||
            hasLauncher.size != count ||
            isSelf.size != count ||
            statsAvailable.size != count ||
            appBytes.size != count ||
            dataBytes.size != count ||
            cacheBytes.size != count ||
            hasLauncher.any { it !in 0..1 } ||
            isSelf.any { it !in 0..1 } ||
            statsAvailable.any { it !in 0..1 } ||
            appBytes.any { it < 0L } ||
            dataBytes.any { it < 0L } ||
            cacheBytes.any { it < 0L }
        ) return null

        val encoded = nativeBuildAppInventory(
            packageNames,
            labels,
            flags,
            hasLauncher,
            isSelf,
            statsAvailable,
            appBytes,
            dataBytes,
            cacheBytes,
        ) ?: return null

        if (encoded.isEmpty() || encoded[0] < 0L || encoded[0] > Int.MAX_VALUE.toLong()) {
            return null
        }
        val rowCount = encoded[0].toInt()
        if (rowCount.toLong() * 6L + 1L != encoded.size.toLong()) {
            return null
        }
        val seen = HashSet<Int>(rowCount)
        for (row in 0 until rowCount) {
            val offset = 1 + row * 6
            val index = encoded[offset]
            if (
                index < 0L || index >= count.toLong() ||
                !seen.add(index.toInt()) ||
                encoded[offset + 1] < 0L ||
                encoded[offset + 2] < 0L ||
                encoded[offset + 3] < 0L ||
                encoded[offset + 4] < 0L ||
                encoded[offset + 5] !in 0L..1L
            ) return null
        }
        return encoded
    }

    fun isBridgeCompatible(): Boolean =
        nativeBridgeVersion() == EXPECTED_BRIDGE_VERSION

    /**
     * Runs foreign-cache filtering over one Kotlin-owned package/statistics snapshot.
     * Output: [availabilityCode, unavailableStatsCount, entryCount, index, bytes, ...].
     */
    fun findForeignCaches(
        packageNames: Array<String>,
        labels: Array<String>,
        cacheBytes: LongArray,
        isSelf: IntArray,
        labelAvailable: IntArray,
        availabilityCode: Int,
        minCacheBytes: Long,
    ): LongArray? {
        val count = packageNames.size
        if (
            labels.size != count ||
            cacheBytes.size != count ||
            isSelf.size != count ||
            labelAvailable.size != count ||
            availabilityCode !in 0..2 ||
            minCacheBytes < 0L ||
            packageNames.any { it.isBlank() } ||
            packageNames.toSet().size != count ||
            cacheBytes.any { it < -1L } ||
            isSelf.any { it !in 0..1 } ||
            labelAvailable.any { it !in 0..1 }
        ) return null

        val encoded = nativeFindForeignCaches(
            packageNames, labels, cacheBytes, isSelf, labelAvailable,
            availabilityCode, minCacheBytes
        ) ?: return null
        if (
            encoded.size < 3 ||
            encoded[0] != availabilityCode.toLong() ||
            encoded[1] < 0L ||
            encoded[1] > count.toLong() ||
            encoded[2] < 0L ||
            encoded[2] > Int.MAX_VALUE.toLong() ||
            3L + encoded[2] * 2L != encoded.size.toLong()
        ) return null

        val expectedUnavailable = packageNames.indices.count {
            isSelf[it] == 0 && cacheBytes[it] == -1L
        }
        if (encoded[1] != expectedUnavailable.toLong()) return null

        val rowCount = encoded[2].toInt()
        val seen = HashSet<Int>(rowCount)
        for (row in 0 until rowCount) {
            val offset = 3 + row * 2
            val index = encoded[offset]
            val bytes = encoded[offset + 1]
            if (
                index < 0L || index >= count.toLong() ||
                !seen.add(index.toInt()) ||
                bytes < minCacheBytes ||
                isSelf[index.toInt()] != 0 ||
                labelAvailable[index.toInt()] != 1 ||
                cacheBytes[index.toInt()] != bytes
            ) return null
        }
        if (availabilityCode != 0 && (encoded[1] != 0L || rowCount != 0)) return null
        return encoded
    }

    /**
     * Selects unused launcher apps from one Kotlin-owned PackageManager /
     * yearly UsageStats snapshot. Output: [count, originalIndex, lastUsedMs, ...].
     */
    fun findUnusedApps(
        packageNames: Array<String>,
        flags: IntArray,
        hasLauncher: IntArray,
        isSelf: IntArray,
        lastUsedMs: LongArray,
        nowMs: Long,
        thresholdDays: Int,
    ): LongArray? {
        val count = packageNames.size
        if (
            flags.size != count ||
            hasLauncher.size != count ||
            isSelf.size != count ||
            lastUsedMs.size != count ||
            packageNames.any { it.isBlank() } ||
            packageNames.toSet().size != count ||
            hasLauncher.any { it !in 0..1 } ||
            isSelf.any { it !in 0..1 } ||
            lastUsedMs.any { it < -1L } ||
            nowMs < 0L ||
            thresholdDays < 0
        ) return null

        val encoded = nativeFindUnusedApps(
            packageNames, flags, hasLauncher, isSelf, lastUsedMs, nowMs, thresholdDays
        ) ?: return null
        if (
            encoded.isEmpty() ||
            encoded[0] < 0L ||
            encoded[0] > Int.MAX_VALUE.toLong() ||
            1L + encoded[0] * 2L != encoded.size.toLong()
        ) return null

        val cutoffMs = nowMs - thresholdDays.toLong() * 86_400_000L
        val latestValidMs = nowMs + 60_000L
        val rowCount = encoded[0].toInt()
        val seen = HashSet<Int>(rowCount)
        var previousTimestamp = Long.MIN_VALUE
        var previousIndex = -1
        for (row in 0 until rowCount) {
            val offset = 1 + row * 2
            val index = encoded[offset]
            val timestamp = encoded[offset + 1]
            if (
                index < 0L || index >= count.toLong() ||
                !seen.add(index.toInt()) ||
                timestamp != lastUsedMs[index.toInt()] ||
                timestamp < 1_262_304_000_000L ||
                timestamp > latestValidMs ||
                timestamp >= cutoffMs ||
                isSelf[index.toInt()] != 0 ||
                hasLauncher[index.toInt()] != 1 ||
                (flags[index.toInt()] and 1) != 0 &&
                    (flags[index.toInt()] and 128) == 0 ||
                timestamp < previousTimestamp ||
                timestamp == previousTimestamp && index.toInt() < previousIndex
            ) return null
            previousTimestamp = timestamp
            previousIndex = index.toInt()
        }
        return encoded
    }

    /**
     * Computes a battery estimate from the same sensor snapshot used by Kotlin.
     * Returns [estimateAvailable, minutesRemaining, isCharging, minutesToFull,
     * lastFullChargeMs, batteryPercent], or null when the native path fails.
     */
    /**
     * Estimates remaining time from timestamped percentage observations.
     * Returns [available, minutes, isCharging, confidencePermille, sampleCount,
     * spanMs, batteryPercent], or null when the native path fails.
     */
    fun estimateBatteryTrend(
        batteryPercent: Int,
        isCharging: Boolean,
        timestampMs: Long,
    ): LongArray? {
        if (batteryPercent !in 0..100 || timestampMs < 0L) return null
        val result = nativeEstimateBatteryTrend(
            batteryPercent, if (isCharging) 1 else 0, timestampMs
        ) ?: return null
        if (
            result.size != 7 || result[0] !in 0L..1L ||
            result[1] !in 0L..(7L * 24L * 60L) ||
            result[2] !in 0L..1L || result[3] !in 0L..1_000L ||
            result[4] !in 0L..256L || result[5] < 0L ||
            result[6] !in 0L..100L
        ) return null
        return result
    }

    fun estimateBattery(
        batteryPercent: Int,
        chargeCounterUah: Long,
        currentNowUa: Int,
        isCharging: Boolean,
        timestampMs: Long,
        lastFullChargeMs: Long,
    ): LongArray? {
        if (batteryPercent !in 0..100 || timestampMs < 0L || lastFullChargeMs < 0L) return null
        val result = nativeEstimateBattery(
            batteryPercent, chargeCounterUah, currentNowUa,
            if (isCharging) 1 else 0, timestampMs, lastFullChargeMs
        ) ?: return null
        if (
            result.size != 6 || result[0] !in 0L..1L ||
            result[1] !in 0L..(7L * 24L * 60L) ||
            result[2] !in 0L..1L || result[3] !in 0L..(24L * 60L) ||
            result[4] != lastFullChargeMs || result[5] !in 0L..100L
        ) return null
        return result
    }

    /**
     * Aggregates a completed Kotlin MediaStore.Downloads snapshot in Rust.
     * Returns [count, totalBytes, oldestTimestampMs], or null for invalid input.
     */
    fun summarizeDownloads(sizes: LongArray, timestampsMs: LongArray): LongArray? {
        if (sizes.size != timestampsMs.size || sizes.any { it < 0L } ||
            timestampsMs.any { it < 0L }) return null
        val result = nativeSummarizeDownloads(sizes, timestampsMs) ?: return null
        if (result.size != 3 || result.any { it < 0L }) return null
        return result
    }

    /**
     * Calculates storage category totals from a completed Kotlin Android API snapshot.
     * Returns [apps, cache, media, downloads, other, hasUsageAccess, hasMediaAccess].
     */
    fun calculateStorageBreakdown(
        totalUsedBytes: Long,
        appsBytes: Long,
        cacheBytes: Long,
        mediaBytes: Long,
        downloadsBytes: Long,
        hasUsageAccess: Boolean,
        hasMediaAccess: Boolean,
    ): LongArray? {
        if (listOf(totalUsedBytes, appsBytes, cacheBytes, mediaBytes, downloadsBytes).any { it < 0L }) {
            return null
        }
        val result = nativeCalculateStorageBreakdown(
            totalUsedBytes,
            appsBytes,
            cacheBytes,
            mediaBytes,
            downloadsBytes,
            hasUsageAccess,
            hasMediaAccess,
        ) ?: return null
        if (
            result.size != 7 ||
            result.take(5).any { it < 0L } ||
            result[5] !in 0L..1L ||
            result[6] !in 0L..1L
        ) return null
        return result
    }

    /**
     * Runs Rust large-file filtering over the exact Kotlin MediaStore snapshot.
     * Returned values are indices into the original input arrays. The host
     * remains responsible for MediaStore enumeration and category selection.
     */
    fun filterLargeFiles(
        uris: Array<String>,
        locations: Array<String>,
        sizes: LongArray,
        volumeCodes: IntArray,
        thresholdBytes: Long,
        includeInternal: Boolean,
        includeSdCard: Boolean,
    ): IntArray? {
        val count = uris.size
        if (
            locations.size != count ||
            sizes.size != count ||
            volumeCodes.size != count ||
            thresholdBytes < 0L ||
            sizes.any { it < 0L } ||
            volumeCodes.any { it !in 0..2 }
        ) return null

        val encoded = nativeFilterLargeFiles(
            uris,
            locations,
            sizes,
            volumeCodes,
            thresholdBytes,
            includeInternal,
            includeSdCard,
        ) ?: return null

        val indices = IntArray(encoded.size)
        val seen = HashSet<Int>(encoded.size)
        for (position in encoded.indices) {
            val value = encoded[position]
            if (value < 0L || value >= count.toLong()) return null
            val index = value.toInt()
            if (!seen.add(index)) return null
            indices[position] = index
        }
        return indices
    }

    /**
     * Builds metadata-only candidate groups. The input arrays must contain
     * the same Kotlin-filtered files in identical original encounter order.
     * Returned indices address that original order, not a compacted Rust list.
     * Null indicates invalid input or a native/JNI allocation failure.
     */
    fun buildDuplicateCandidates(
        canonicalKeys: Array<String>,
        displayNames: Array<String>,
        locations: Array<String>,
        sizes: LongArray,
        modifiedTimes: LongArray,
        minimumSizeBytes: Long,
    ): List<RustNativeCandidateGroup>? {
        val count = canonicalKeys.size
        if (
            displayNames.size != count ||
            locations.size != count ||
            sizes.size != count ||
            modifiedTimes.size != count ||
            minimumSizeBytes < 0L ||
            sizes.any { it < 0L } ||
            modifiedTimes.any { it < 0L }
        ) {
            return null
        }

        val encoded = nativeBuildDuplicateCandidates(
            canonicalKeys,
            displayNames,
            locations,
            sizes,
            modifiedTimes,
            minimumSizeBytes,
        ) ?: return null

        if (encoded.isEmpty() || encoded[0] < 0L || encoded[0] > Int.MAX_VALUE.toLong()) {
            return null
        }

        val groupCount = encoded[0].toInt()
        // Each group needs at least four encoded values: size, count, two indices.
        if (groupCount > (encoded.size - 1) / 4) return null
        val groups = ArrayList<RustNativeCandidateGroup>(groupCount)
        var cursor = 1
        repeat(groupCount) {
            if (cursor + 1 >= encoded.size) return null
            val sizeBytes = encoded[cursor++]
            val indexCountLong = encoded[cursor++]
            if (sizeBytes < 0L || indexCountLong < 2L || indexCountLong > Int.MAX_VALUE.toLong()) {
                return null
            }
            val indexCount = indexCountLong.toInt()
            if (indexCount > encoded.size - cursor) return null
            val indices = IntArray(indexCount)
            for (index in 0 until indexCount) {
                val value = encoded[cursor++]
                if (value < 0L || value > Int.MAX_VALUE.toLong() || value >= count.toLong()) {
                    return null
                }
                indices[index] = value.toInt()
            }
            groups += RustNativeCandidateGroup(sizeBytes, indices)
        }
        if (cursor != encoded.size) return null
        return groups
    }

    /**
     * Takes ownership of a ParcelFileDescriptor detached immediately before
     * the call. The caller must not close or reuse the detached descriptor.
     */
    fun fingerprintDetachedDescriptor(fd: Int, expectedSize: Long): String? {
        if (fd < 0 || expectedSize < 0L) return null
        return nativeFingerprintDetachedDescriptor(fd, expectedSize)
    }


    // Analysis snapshot section status: 0 not-run, 1 complete, 2 partial,
    // 3 permission-denied, 4 unsupported, 5 failed (partial rows may be retained).
    const val SNAPSHOT_NOT_RUN = 0
    const val SNAPSHOT_COMPLETE = 1
    const val SNAPSHOT_PARTIAL = 2
    const val SNAPSHOT_PERMISSION_DENIED = 3
    const val SNAPSHOT_UNSUPPORTED = 4
    const val SNAPSHOT_FAILED = 5

    fun createAnalysisSnapshot(generatedAtMs: Long): Long =
        if (generatedAtMs < 0L) 0L else nativeCreateAnalysisSnapshot(generatedAtMs)

    fun destroyAnalysisSnapshot(handle: Long): Int =
        if (handle <= 0L) STATUS_INVALID_HANDLE else nativeDestroyAnalysisSnapshot(handle)

    fun setAnalysisSnapshotPermissions(handle: Long, hasAllFilesAccess: Boolean, hasUsageAccess: Boolean): Int =
        if (handle <= 0L) STATUS_INVALID_HANDLE
        else nativeSetAnalysisSnapshotPermissions(handle, hasAllFilesAccess, hasUsageAccess)

    fun setAnalysisSnapshotCache(
        handle: Long, appBytes: Long, appFiles: Int, externalBytes: Long, externalFiles: Int,
        sectionStatus: Int = SNAPSHOT_COMPLETE, failedItems: Long = 0L,
    ): Int = if (handle <= 0L) STATUS_INVALID_HANDLE
    else if (sectionStatus !in SNAPSHOT_NOT_RUN..SNAPSHOT_FAILED || failedItems < 0L ||
        appBytes < 0L || appFiles < 0 || externalBytes < 0L || externalFiles < 0 ||
        (sectionStatus == SNAPSHOT_PARTIAL && failedItems == 0L) ||
        (sectionStatus != SNAPSHOT_PARTIAL && failedItems != 0L)
    ) STATUS_INVALID_ARGUMENT
    else nativeSetAnalysisSnapshotCache(
        handle, appBytes, appFiles, externalBytes, externalFiles, sectionStatus, failedItems,
    )

    fun setAnalysisSnapshotDownloads(
        handle: Long, count: Long, totalBytes: Long, oldestTimestampMs: Long,
        sectionStatus: Int = SNAPSHOT_COMPLETE, failedItems: Long = 0L,
        hasData: Boolean = sectionStatus == SNAPSHOT_COMPLETE ||
            sectionStatus == SNAPSHOT_PARTIAL || sectionStatus == SNAPSHOT_FAILED,
    ): Int = if (handle <= 0L) STATUS_INVALID_HANDLE
    else if (sectionStatus !in SNAPSHOT_NOT_RUN..SNAPSHOT_FAILED || failedItems < 0L ||
        count < 0L || totalBytes < 0L || oldestTimestampMs < 0L
    ) STATUS_INVALID_ARGUMENT
    else nativeSetAnalysisSnapshotDownloads(
        handle, count, totalBytes, oldestTimestampMs, hasData, sectionStatus, failedItems,
    )

    fun setAnalysisSnapshotLargeFiles(
        handle: Long, uris: Array<String>, names: Array<String>, paths: Array<String>,
        locations: Array<String>, sizes: LongArray, media: IntArray, modifiedTimes: LongArray,
        sectionStatus: Int = SNAPSHOT_COMPLETE, failedItems: Long = 0L,
        hasData: Boolean = sectionStatus == SNAPSHOT_COMPLETE ||
            sectionStatus == SNAPSHOT_PARTIAL || sectionStatus == SNAPSHOT_FAILED,
    ): Int {
        val count = uris.size
        if (handle <= 0L) return STATUS_INVALID_HANDLE
        if (sectionStatus !in SNAPSHOT_NOT_RUN..SNAPSHOT_FAILED || failedItems < 0L ||
            (sectionStatus == SNAPSHOT_PARTIAL && failedItems == 0L) ||
            (sectionStatus != SNAPSHOT_PARTIAL && failedItems != 0L) ||
            names.size != count || paths.size != count || locations.size != count ||
            sizes.size != count || media.size != count || modifiedTimes.size != count ||
            (hasData != (sectionStatus == SNAPSHOT_COMPLETE || sectionStatus == SNAPSHOT_PARTIAL ||
                sectionStatus == SNAPSHOT_FAILED)) ||
            sizes.any { it < 0L } || modifiedTimes.any { it < 0L } || media.any { it !in 0..1 }
        ) return STATUS_INVALID_ARGUMENT
        return nativeSetAnalysisSnapshotLargeFiles(
            handle, uris, names, paths, locations, sizes, media, modifiedTimes,
            hasData, sectionStatus, failedItems,
        )
    }

    fun setAnalysisSnapshotDuplicates(
        handle: Long, hashes: Array<String>, groupSizes: LongArray, wastedBytes: LongArray,
        offsets: IntArray, uris: Array<String>, names: Array<String>, paths: Array<String>,
        locations: Array<String>, fileSizes: LongArray, media: IntArray, modifiedTimes: LongArray,
        sectionStatus: Int = SNAPSHOT_COMPLETE, failedItems: Long = 0L,
        hasData: Boolean = sectionStatus == SNAPSHOT_COMPLETE ||
            sectionStatus == SNAPSHOT_PARTIAL || sectionStatus == SNAPSHOT_FAILED,
    ): Int {
        val fileCount = uris.size
        if (handle <= 0L) return STATUS_INVALID_HANDLE
        if (sectionStatus !in SNAPSHOT_NOT_RUN..SNAPSHOT_FAILED || failedItems < 0L ||
            (sectionStatus == SNAPSHOT_PARTIAL && failedItems == 0L) ||
            (sectionStatus != SNAPSHOT_PARTIAL && failedItems != 0L) ||
            hasData != (sectionStatus == SNAPSHOT_COMPLETE || sectionStatus == SNAPSHOT_PARTIAL ||
                sectionStatus == SNAPSHOT_FAILED) ||
            groupSizes.size != hashes.size || wastedBytes.size != hashes.size ||
            offsets.size != hashes.size + 1 || offsets.firstOrNull() != 0 ||
            offsets.lastOrNull() != fileCount || offsets.any { it < 0 } ||
            (1 until offsets.size).any { offsets[it] < offsets[it - 1] } ||
            names.size != fileCount || paths.size != fileCount || locations.size != fileCount ||
            fileSizes.size != fileCount || media.size != fileCount || modifiedTimes.size != fileCount ||
            groupSizes.any { it < 0L } || wastedBytes.any { it < 0L } ||
            fileSizes.any { it < 0L } || modifiedTimes.any { it < 0L } || media.any { it !in 0..1 }
        ) return STATUS_INVALID_ARGUMENT
        return nativeSetAnalysisSnapshotDuplicates(
            handle, hashes, groupSizes, wastedBytes, offsets, uris, names, paths, locations,
            fileSizes, media, modifiedTimes, hasData, sectionStatus, failedItems,
        )
    }

    fun setAnalysisSnapshotUnusedApps(
        handle: Long, packages: Array<String>, labels: Array<String>, lastUsedMs: LongArray,
        insufficientHistory: Boolean, daysAvailable: Int,
        sectionStatus: Int = SNAPSHOT_COMPLETE, failedItems: Long = 0L,
        hasData: Boolean = sectionStatus == SNAPSHOT_COMPLETE ||
            sectionStatus == SNAPSHOT_PARTIAL || sectionStatus == SNAPSHOT_FAILED,
    ): Int {
        if (handle <= 0L) return STATUS_INVALID_HANDLE
        if (sectionStatus !in SNAPSHOT_NOT_RUN..SNAPSHOT_FAILED || failedItems < 0L ||
            daysAvailable < 0 || packages.size != labels.size || packages.size != lastUsedMs.size ||
            lastUsedMs.any { it < 0L } ||
            (sectionStatus == SNAPSHOT_PARTIAL && failedItems == 0L) ||
            (sectionStatus != SNAPSHOT_PARTIAL && failedItems != 0L) ||
            (hasData != (sectionStatus == SNAPSHOT_COMPLETE || sectionStatus == SNAPSHOT_PARTIAL ||
                sectionStatus == SNAPSHOT_FAILED))
        ) return STATUS_INVALID_ARGUMENT
        return nativeSetAnalysisSnapshotUnusedApps(
            handle, packages, labels, lastUsedMs, insufficientHistory, daysAvailable,
            hasData, sectionStatus, failedItems,
        )
    }

    fun setAnalysisSnapshotForeignCaches(
        handle: Long, packages: Array<String>, labels: Array<String>, cacheBytes: LongArray,
        sectionStatus: Int = SNAPSHOT_COMPLETE, failedItems: Long = 0L,
    ): Int {
        if (handle <= 0L) return STATUS_INVALID_HANDLE
        if (sectionStatus !in SNAPSHOT_NOT_RUN..SNAPSHOT_FAILED || failedItems < 0L ||
            packages.size != labels.size || packages.size != cacheBytes.size || cacheBytes.any { it < 0L }
        ) return STATUS_INVALID_ARGUMENT
        return nativeSetAnalysisSnapshotForeignCaches(
            handle, packages, labels, cacheBytes, sectionStatus, failedItems,
        )
    }

    /** [generatedAtMs, availableSections, fullyComplete, recordCount, allFiles, usageAccess]. */
    fun analysisSnapshotSummary(handle: Long): LongArray? =
        if (handle <= 0L) null else nativeAnalysisSnapshotSummary(handle)



    /**
     * Reads and validates the versioned renderer-neutral presentation transfer.
     * This is diagnostic only; it does not feed Compose rendering.
     */
    fun readAnalysisPresentation(handle: Long): RustAnalysisPresentationModel? {
        if (handle <= 0L) return null
        val values = nativeProjectAnalysisPresentation(handle) ?: return null
        return runCatching {
            var position = 0
            fun next(): Long = values.getOrNull(position++)
                ?: throw IllegalArgumentException("Truncated native Analysis presentation")
            fun flag(): Boolean = next().also { require(it in 0L..1L) } == 1L
            fun intValue(): Int = next().also { require(it in 0L..Int.MAX_VALUE.toLong()) }.toInt()
            require(next() == 1L) { "Unsupported native Analysis presentation version" }
            val generatedAtMs = next().also { require(it >= 0L) }
            val allFiles = flag()
            val usage = flag()
            val available = intValue()
            val complete = flag()
            val records = next().also { require(it >= 0L) }
            val sections = List(intValue()) {
                val kind = intValue()
                val status = intValue()
                require(status in SNAPSHOT_NOT_RUN..SNAPSHOT_FAILED)
                val hasData = flag()
                val isAvailable = flag()
                val failed = next().also { require(it >= 0L) }
                val sectionRecords = next().also { require(it >= 0L) }
                require((status == SNAPSHOT_PARTIAL || status == SNAPSHOT_FAILED) || failed == 0L)
                RustAnalysisSectionPresentation(
                    kind, status, hasData, isAvailable, failed, sectionRecords,
                )
            }
            require(sections.size == 6)
            require(sections.map { it.kind } == (0..5).toList())
            require(position == values.size) { "Unexpected trailing Analysis presentation values" }
            require(available == sections.count { it.available })
            require(complete == sections.all { it.status == SNAPSHOT_COMPLETE })
            RustAnalysisPresentationModel(
                generatedAtMs, allFiles, usage, available, complete, records, sections,
            )
        }.getOrNull()
    }

    /**
     * Compares the native presentation transfer with the same snapshot's
     * independent Kotlin readback. Returns false on any mismatch.
     */
    fun validateAnalysisPresentationProjection(handle: Long): Boolean {
        val snapshot = readAnalysisSnapshot(handle) ?: return false
        val actual = readAnalysisPresentation(handle) ?: return false
        val expectedSections = listOf(
            snapshot.cacheState to 0L,
            snapshot.largeFilesState to (snapshot.largeFiles?.size?.toLong() ?: 0L),
            snapshot.downloadsState to 0L,
            snapshot.duplicatesState to (snapshot.duplicates?.sumOf { it.files.size.toLong() } ?: 0L),
            snapshot.unusedAppsState to (snapshot.unusedApps?.size?.toLong() ?: 0L),
            snapshot.foreignCachesState to (snapshot.foreignCaches?.size?.toLong() ?: 0L),
        )
        val expectedAvailable = expectedSections.count { (state, _) ->
            state.hasData && state.status in SNAPSHOT_COMPLETE..SNAPSHOT_PARTIAL
        }
        val expectedComplete = expectedSections.all { it.first.status == SNAPSHOT_COMPLETE }
        val expectedRecords = expectedSections.sumOf { it.second }
        return actual.generatedAtMs == snapshot.generatedAtMs &&
            actual.hasAllFilesAccess == snapshot.hasAllFilesAccess &&
            actual.hasUsageAccess == snapshot.hasUsageAccess &&
            actual.availableSections == expectedAvailable &&
            actual.fullyComplete == expectedComplete &&
            actual.recordCount == expectedRecords &&
            actual.sections.indices.all { index ->
                val (state, recordCount) = expectedSections[index]
                val section = actual.sections[index]
                section.kind == index &&
                    section.status == state.status &&
                    section.hasData == state.hasData &&
                    section.available == (state.hasData &&
                        state.status in SNAPSHOT_COMPLETE..SNAPSHOT_PARTIAL) &&
                    section.failedItems == state.failedItems &&
                    section.recordCount == recordCount
            }
    }

    internal fun projectAnalysisLists(
        handle: Long,
        query: String,
        sortMode: AnalysisSort,
        nowMs: Long,
    ): RustAnalysisListProjection? =
        readAnalysisListProjection(handle, query, sortMode, nowMs)

    internal fun pruneAnalysisSnapshot(
        handle: Long,
        deletedUris: Array<String>,
    ): RustAnalysisDeletionProjection? {
        if (handle <= 0L) return null
        val values = nativePruneAnalysisSnapshot(handle, deletedUris) ?: return null
        return runCatching {
            var position = 0
            fun next(): Long = values.getOrNull(position++)
                ?: throw IllegalArgumentException("Truncated native Analysis deletion projection")
            fun count(): Int = next().also {
                require(it in 0L..Int.MAX_VALUE.toLong())
                require(it <= (values.size - position).toLong())
            }.toInt()
            fun indices(): IntArray = IntArray(count()) {
                next().also { require(it in 0L..Int.MAX_VALUE.toLong()) }.toInt()
            }

            require(next() == 1L) { "Unsupported native Analysis deletion projection version" }
            val bigFiles = indices()
            val duplicateGroups = List(count()) {
                val groupIndex = next().also {
                    require(it in 0L..Int.MAX_VALUE.toLong())
                }.toInt()
                val fileIndices = indices()
                require(fileIndices.size >= 2)
                RustAnalysisDuplicateGroupProjection(groupIndex, fileIndices)
            }
            val recordCount = next().also { require(it >= 0L) }
            require(position == values.size) { "Unexpected native Analysis deletion projection fields" }
            RustAnalysisDeletionProjection(bigFiles, duplicateGroups, recordCount)
        }.getOrNull()
    }

    private fun readAnalysisListProjection(
        handle: Long,
        query: String,
        sortMode: AnalysisSort,
        nowMs: Long,
    ): RustAnalysisListProjection? {
        if (handle <= 0L || nowMs < 0L) return null
        val mode = when (sortMode) {
            AnalysisSort.SIZE_DESC -> 0
            AnalysisSort.SIZE_ASC -> 1
            AnalysisSort.NAME -> 2
            AnalysisSort.DATE -> 3
        }
        val values = nativeProjectAnalysisLists(handle, query, mode, nowMs) ?: return null
        return runCatching {
            var position = 0
            fun next(): Long = values.getOrNull(position++)
                ?: throw IllegalArgumentException("Truncated native Analysis list projection")
            fun count(): Int = next().also {
                require(it in 0L..Int.MAX_VALUE.toLong())
                require(it <= (values.size - position).toLong())
            }.toInt()
            fun indices(): IntArray = IntArray(count()) {
                next().also { require(it in 0L..Int.MAX_VALUE.toLong()) }.toInt()
            }

            require(next() == 5L) { "Unsupported native Analysis list projection version" }
            val bigFiles = indices()
            val visibleBigFiles = indices()
            val duplicateGroups = List(count()) {
                val groupIndex = next().also { require(it in 0L..Int.MAX_VALUE.toLong()) }.toInt()
                RustAnalysisDuplicateGroupProjection(groupIndex, indices())
            }
            val visibleDuplicateGroups = List(count()) {
                val groupIndex = next().also { require(it in 0L..Int.MAX_VALUE.toLong()) }.toInt()
                RustAnalysisDuplicateGroupProjection(groupIndex, indices())
            }
            val duplicateDeletionGroups = List(count()) {
                val groupIndex = next().also { require(it in 0L..Int.MAX_VALUE.toLong()) }.toInt()
                RustAnalysisDuplicateGroupProjection(groupIndex, indices()).also {
                    require(it.fileIndices.isNotEmpty())
                }
            }
            val duplicateGroupCount = next().also {
                require(it in 0L..Int.MAX_VALUE.toLong())
                require(it == duplicateGroups.size.toLong())
            }.toInt()
            val duplicateFileCount = next().also {
                require(it in 0L..Int.MAX_VALUE.toLong())
            }.toInt()
            val duplicateWastedBytes = next()
            val unusedApps = indices()
            val visibleUnusedApps = indices()
            val foreignCaches = indices()
            val historyInsufficient = next().also { require(it in 0L..1L) } == 1L
            val historyDays = next().also { require(it in 0L..Int.MAX_VALUE.toLong()) }.toInt()
            require(position == values.size) { "Unexpected trailing native Analysis list projection values" }
            RustAnalysisListProjection(
                bigFiles, visibleBigFiles, duplicateGroups, visibleDuplicateGroups,
                duplicateDeletionGroups, duplicateGroupCount, duplicateFileCount,
                duplicateWastedBytes, unusedApps, visibleUnusedApps, foreignCaches,
                historyInsufficient, historyDays,
            )
        }.getOrNull()
    }

    /**
     * Compares Rust indices with an independent Kotlin projection of the same
     * registered snapshot. Returns false on the first mismatch or JNI failure.
     */
    fun validateAnalysisListProjection(
        handle: Long,
        result: AnalysisResult,
        query: String,
        sortMode: AnalysisSort,
        nowMs: Long,
    ): Boolean {
        val readback = readAnalysisSnapshot(handle) ?: return false
        return compareAnalysisListProjection(handle, result, readback, query, sortMode, nowMs)
    }

    private fun compareAnalysisListProjection(
        handle: Long,
        result: AnalysisResult,
        readback: RustAnalysisSnapshotReadback,
        query: String,
        sortMode: AnalysisSort,
        nowMs: Long,
    ): Boolean {
        val actual = readAnalysisListProjection(handle, query, sortMode, nowMs) ?: return false

        val bigCandidates = if (readback.largeFilesState.hasData) {
            result.bigFiles.mapIndexedNotNull { index, file ->
                if (AnalysisSorter.matchesSearch(file.name, query)) index to file else null
            }
        } else emptyList()
        val bigSorted = when (sortMode) {
            AnalysisSort.SIZE_DESC -> bigCandidates.sortedByDescending { it.second.sizeBytes }
            AnalysisSort.SIZE_ASC -> bigCandidates.sortedBy { it.second.sizeBytes }
            AnalysisSort.NAME -> bigCandidates.sortedBy { it.second.name.lowercase() }
            AnalysisSort.DATE -> bigCandidates
        }.map { it.first }.toIntArray()
        if (!actual.bigFileIndices.contentEquals(bigSorted)) {
            android.util.Log.w("RustNativeBridge", "Analysis list projection mismatch: mode=${sortMode.id}, query='${query.take(40)}', section=large_files")
            return false
        }

        val visibleBigSorted = bigSorted.take(30).toIntArray()
        if (!actual.visibleBigFileIndices.contentEquals(visibleBigSorted)) {
            android.util.Log.w("RustNativeBridge", "Analysis list projection mismatch: mode=${sortMode.id}, query='${query.take(40)}', section=visible_large_files")
            return false
        }

        data class ExpectedGroup(
            val groupIndex: Int,
            val fileIndices: IntArray,
            val wastedBytes: Long,
            val firstName: String,
        )
        val duplicateCandidates = if (readback.duplicatesState.hasData) {
            result.duplicateGroups.mapIndexedNotNull { groupIndex, group ->
                val seenUris = HashSet<String>()
                val sanitized = group.files.mapIndexedNotNull { fileIndex, file ->
                    if (file.sizeBytes > 0L && seenUris.add(file.uri.toString())) fileIndex else null
                }
                if (sanitized.size < 2) {
                    null
                } else {
                    val keeper = sanitized.first()
                    val matching = if (query.isBlank()) sanitized else sanitized.filter {
                        AnalysisSorter.matchesSearch(group.files[it].name, query)
                    }
                    val visible = if (query.isBlank()) {
                        sanitized
                    } else if (matching.none { group.files[it] == group.files[keeper] }) {
                        listOf(keeper) + matching
                    } else {
                        matching
                    }
                    if (visible.size < 2) {
                        null
                    } else {
                        ExpectedGroup(
                            groupIndex = groupIndex,
                            fileIndices = visible.toIntArray(),
                            wastedBytes = group.sizeBytes * (visible.size - 1).toLong(),
                            firstName = group.files[visible.first()].name.lowercase(),
                        )
                    }
                }
            }
        } else emptyList()
        val duplicateSorted = when (sortMode) {
            AnalysisSort.SIZE_DESC -> duplicateCandidates.sortedByDescending { it.wastedBytes }
            AnalysisSort.SIZE_ASC -> duplicateCandidates.sortedBy { it.wastedBytes }
            AnalysisSort.NAME -> duplicateCandidates.sortedBy { it.firstName }
            AnalysisSort.DATE -> duplicateCandidates
        }
        val duplicateMatches = actual.duplicateGroups.size == duplicateSorted.size &&
            actual.duplicateGroups.indices.all { index ->
                val native = actual.duplicateGroups[index]
                val kotlin = duplicateSorted[index]
                native.groupIndex == kotlin.groupIndex &&
                    native.fileIndices.contentEquals(kotlin.fileIndices)
            }
        if (!duplicateMatches) {
            android.util.Log.w("RustNativeBridge", "Analysis list projection mismatch: mode=${sortMode.id}, query='${query.take(40)}', section=duplicates")
            return false
        }

        val expectedVisibleDuplicateGroups = duplicateSorted.take(10).map { group ->
            RustAnalysisDuplicateGroupProjection(
                group.groupIndex,
                group.fileIndices.take(4).toIntArray(),
            )
        }
        val visibleDuplicateMatches =
            actual.visibleDuplicateGroups.size == expectedVisibleDuplicateGroups.size &&
                actual.visibleDuplicateGroups.indices.all { index ->
                    val native = actual.visibleDuplicateGroups[index]
                    val expected = expectedVisibleDuplicateGroups[index]
                    native.groupIndex == expected.groupIndex &&
                        native.fileIndices.contentEquals(expected.fileIndices)
                }
        if (!visibleDuplicateMatches) {
            android.util.Log.w("RustNativeBridge", "Analysis list projection mismatch: mode=${sortMode.id}, query='${query.take(40)}', section=visible_duplicates")
            return false
        }
        val expectedDuplicateDeletionGroups = duplicateSorted.mapNotNull { group ->
            val candidates = group.fileIndices.drop(1)
            candidates.takeIf { it.isNotEmpty() }?.let {
                RustAnalysisDuplicateGroupProjection(group.groupIndex, it.toIntArray())
            }
        }
        val cleanupMatches =
            actual.duplicateDeletionGroups.size == expectedDuplicateDeletionGroups.size &&
                actual.duplicateDeletionGroups.indices.all { index ->
                    val native = actual.duplicateDeletionGroups[index]
                    val expected = expectedDuplicateDeletionGroups[index]
                    native.groupIndex == expected.groupIndex &&
                        native.fileIndices.contentEquals(expected.fileIndices)
                }
        if (!cleanupMatches) {
            android.util.Log.w("RustNativeBridge", "Analysis list projection mismatch: mode=${sortMode.id}, query='${query.take(40)}', section=duplicate_cleanup")
            return false
        }

        val expectedDuplicateFileCount = duplicateSorted.sumOf {
            (it.fileIndices.size - 1).coerceAtLeast(0)
        }
        val expectedDuplicateWastedBytes = duplicateSorted.fold(0L) { total, group ->
            total + group.wastedBytes
        }
        if (actual.duplicateGroupCount != duplicateSorted.size ||
            actual.duplicateFileCount != expectedDuplicateFileCount ||
            actual.duplicateWastedBytes != expectedDuplicateWastedBytes
        ) {
            android.util.Log.w("RustNativeBridge", "Analysis list projection mismatch: mode=${sortMode.id}, query='${query.take(40)}', section=duplicate_summary")
            return false
        }

        val unusedCandidates = if (readback.unusedAppsState.hasData) {
            result.unusedApps.apps.mapIndexedNotNull { index, app ->
                if (AnalysisSorter.matchesSearch(app.label, app.packageName, query)) index to app else null
            }
        } else emptyList()
        val unusedSorted = when (sortMode) {
            AnalysisSort.SIZE_DESC, AnalysisSort.DATE -> unusedCandidates.sortedBy { it.second.lastUsedMs }
            AnalysisSort.SIZE_ASC -> unusedCandidates.sortedByDescending { it.second.lastUsedMs }
            AnalysisSort.NAME -> unusedCandidates.sortedBy { it.second.label.lowercase() }
        }
        val unusedIndices = unusedSorted.map { it.first }.toIntArray()
        val cutoff = nowMs - 60L * 24 * 60 * 60 * 1000
        val visibleUnusedIndices = if (readback.insufficientHistory == true) {
            intArrayOf()
        } else {
            unusedSorted.filter { it.second.lastUsedMs in 1L until cutoff }
                .take(15)
                .map { it.first }
                .toIntArray()
        }
        if (!actual.unusedAppIndices.contentEquals(unusedIndices) ||
            !actual.visibleUnusedAppIndices.contentEquals(visibleUnusedIndices) ||
            actual.unusedHistoryInsufficient != (readback.insufficientHistory ?: false) ||
            actual.unusedHistoryDaysAvailable != (readback.daysOfHistoryAvailable ?: 0)
        ) {
            android.util.Log.w("RustNativeBridge", "Analysis list projection mismatch: mode=${sortMode.id}, query='${query.take(40)}', section=unused_apps")
            return false
        }

        val foreignIndices = if (readback.foreignCachesState.hasData) {
            result.foreignCaches.mapIndexedNotNull { index, row ->
                if (AnalysisSorter.matchesSearch(row.label, row.packageName, query)) index else null
            }.toIntArray()
        } else intArrayOf()
        if (!actual.foreignCacheIndices.contentEquals(foreignIndices)) {
            android.util.Log.w("RustNativeBridge", "Analysis list projection mismatch: mode=${sortMode.id}, query='${query.take(40)}', section=foreign_caches")
            return false
        }
        return true
    }

    /**
     * Runs deterministic query/sort combinations against the same snapshot
     * before its handle is released. The current UI remains Kotlin-rendered.
     */
    fun validateAnalysisListProjectionSuite(
        handle: Long,
        result: AnalysisResult,
        nowMs: Long,
    ): Int? {
        val readback = readAnalysisSnapshot(handle) ?: return null
        val queries = linkedSetOf("", "a", "A", "__ohshoot_no_match__")
        val sample = result.duplicateGroups.firstOrNull()?.files?.getOrNull(1)?.name
            ?: result.bigFiles.firstOrNull()?.name
            ?: result.unusedApps.apps.firstOrNull()?.label
            ?: result.foreignCaches.firstOrNull()?.packageName
        sample?.takeIf { it.isNotBlank() }?.let {
            queries += it
            queries += it.uppercase()
        }

        val modes = listOf(
            AnalysisSort.SIZE_DESC, AnalysisSort.SIZE_ASC,
            AnalysisSort.NAME, AnalysisSort.DATE,
        )
        var comparisons = 0
        for (mode in modes) {
            for (query in queries) {
                if (!compareAnalysisListProjection(
                        handle, result, readback, query, mode, nowMs,
                    )
                ) {
                    return null
                }
                comparisons++
            }
        }
        return comparisons
    }

    /**
     * Reads every owned field back from native memory and validates it against
     * the Kotlin acquisition result. The wire parser is strict and versioned.
     */
    private fun readAnalysisSnapshot(handle: Long): RustAnalysisSnapshotReadback? {
        val tokens = nativeReadAnalysisSnapshot(handle) ?: return null
        return runCatching {
            var index = 0
            fun next(): String = tokens.getOrNull(index++)
                ?: throw IllegalArgumentException("Truncated native snapshot")
            fun number(): Long = next().toLong().also { require(it >= 0L) }
            fun integer(): Int = number().also { require(it <= Int.MAX_VALUE.toLong()) }.toInt()
            fun flag(): Boolean = next().toInt().also { require(it in 0..1) } == 1
            fun section(): RustAnalysisSectionState {
                val status = next().toInt().also { require(it in SNAPSHOT_NOT_RUN..SNAPSHOT_FAILED) }
                val failed = number()
                val hasData = flag()
                require((status == SNAPSHOT_COMPLETE || status == SNAPSHOT_PARTIAL ||
                    status == SNAPSHOT_FAILED) == hasData || status == SNAPSHOT_FAILED && !hasData)
                require(status == SNAPSHOT_PARTIAL || status == SNAPSHOT_FAILED || failed == 0L)
                return RustAnalysisSectionState(status, failed, hasData)
            }
            fun file(): RustAnalysisFileSnapshot = RustAnalysisFileSnapshot(
                next(), next(), next(), next(), number(), flag(), number(),
            )
            fun rowsCount(): Int = integer().also {
                require(it <= tokens.size - index)
            }

            require(next() == "1") { "Unsupported native snapshot wire version" }
            val generatedAtMs = number()
            val allFiles = flag()
            val usage = flag()

            val cacheState = section()
            val cache = if (cacheState.hasData) LongArray(4) { number() } else null

            val largeState = section()
            val large = if (largeState.hasData) List(rowsCount()) { file() } else null

            val downloadsState = section()
            val downloads = if (downloadsState.hasData) LongArray(3) { number() } else null

            val duplicatesState = section()
            val duplicates = if (duplicatesState.hasData) List(rowsCount()) {
                val hash = next()
                val size = number()
                val wasted = number()
                val files = List(rowsCount()) { file() }
                require(files.size >= 2 && files.all { it.sizeBytes == size })
                RustAnalysisDuplicateSnapshot(hash, size, wasted, files)
            } else null

            val unusedState = section()
            val insufficient = if (unusedState.hasData) flag() else null
            val days = if (unusedState.hasData) integer() else null
            val unused = if (unusedState.hasData) List(rowsCount()) {
                RustAnalysisUnusedAppSnapshot(next(), next(), number())
            } else null

            val foreignState = section()
            val foreign = if (foreignState.hasData) List(rowsCount()) {
                RustAnalysisForeignCacheSnapshot(next(), next(), number())
            } else null
            require(index == tokens.size) { "Unexpected trailing native snapshot tokens" }

            RustAnalysisSnapshotReadback(
                generatedAtMs, allFiles, usage, cacheState, cache, largeState, large,
                downloadsState, downloads, duplicatesState, duplicates, unusedState,
                insufficient, days, unused, foreignState, foreign,
            )
        }.getOrNull()
    }

    private fun RustAnalysisSnapshotReadback.matches(
        result: AnalysisResult,
        generatedAtMs: Long,
        downloadsAcquisition: AnalysisAcquisition<DownloadsInfo>,
        foreignAcquisition: AnalysisAcquisition<List<ForeignCacheInfo>>,
        cacheAcquisition: AnalysisAcquisition<CacheInfo>,
        largeFilesAcquisition: AnalysisAcquisition<List<BigFile>>,
        unusedAppsAcquisition: AnalysisAcquisition<UnusedAppsResult>,
        duplicatesAcquisition: AnalysisAcquisition<List<DuplicateGroup>>,
    ): Boolean {
        fun matchesOutcome(state: RustAnalysisSectionState, outcome: AnalysisAcquisition<*>) =
            state.status == outcome.status.snapshotCode &&
                state.failedItems == outcome.failedItems &&
                state.hasData == (outcome.data != null)
        val cacheValue = cacheAcquisition.data
        val downloadsValue = downloadsAcquisition.data
        val expectedLarge = largeFilesAcquisition.data.orEmpty().map {
            RustAnalysisFileSnapshot(it.uri.toString(), it.name, it.path, it.location,
                it.sizeBytes, it.isMedia, it.modifiedTime)
        }
        val expectedDuplicates = duplicatesAcquisition.data?.map { group ->
            RustAnalysisDuplicateSnapshot(group.hash, group.sizeBytes, group.wastedBytes,
                group.files.map {
                    RustAnalysisFileSnapshot(it.uri.toString(), it.name, it.path, it.location,
                        it.sizeBytes, it.isMedia, it.modifiedTime)
                })
        }
        val unusedValue = unusedAppsAcquisition.data
        val expectedUnused = unusedValue?.apps?.map {
            RustAnalysisUnusedAppSnapshot(it.packageName, it.label, it.lastUsedMs)
        }
        val expectedForeign = foreignAcquisition.data.orEmpty().map {
            RustAnalysisForeignCacheSnapshot(it.packageName, it.label, it.cacheBytes)
        }
        return generatedAtMs == this.generatedAtMs &&
            hasAllFilesAccess == result.hasAllFilesAccess &&
            hasUsageAccess == result.hasUsageAccess &&
            matchesOutcome(cacheState, cacheAcquisition) &&
            (if (cacheState.hasData) cache?.contentEquals(longArrayOf(
                requireNotNull(cacheValue).appCacheBytes, cacheValue.appCacheFiles.toLong(),
                cacheValue.externalCacheBytes, cacheValue.externalCacheFiles.toLong(),
            )) == true else cache == null) &&
            matchesOutcome(largeFilesState, largeFilesAcquisition) &&
            (if (largeFilesState.hasData) largeFiles == expectedLarge else largeFiles == null) &&
            matchesOutcome(downloadsState, downloadsAcquisition) &&
            (if (downloadsState.hasData) downloads?.contentEquals(longArrayOf(
                requireNotNull(downloadsValue).count.toLong(), downloadsValue.totalBytes,
                downloadsValue.oldestTimestampMs,
            )) == true else downloads == null) &&
            matchesOutcome(duplicatesState, duplicatesAcquisition) &&
            (if (duplicatesState.hasData) duplicates == expectedDuplicates else duplicates == null) &&
            matchesOutcome(unusedAppsState, unusedAppsAcquisition) &&
            (if (unusedAppsState.hasData) {
                insufficientHistory == requireNotNull(unusedValue).insufficientHistory &&
                    daysOfHistoryAvailable == unusedValue.daysOfHistoryAvailable &&
                    unusedApps == expectedUnused
            } else {
                insufficientHistory == null && daysOfHistoryAvailable == null && unusedApps == null
            }) &&
            matchesOutcome(foreignCachesState, foreignAcquisition) &&
            (if (foreignCachesState.hasData) foreignCaches == expectedForeign else foreignCaches == null)
    }

    // Incremental writes: each acquisition stage commits its section as soon as
    // Kotlin's Android-backed query returns. Rust owns the copied section data
    // while later stages are still running.
    fun writeAnalysisSnapshotCache(
        handle: Long,
        acquisition: AnalysisAcquisition<CacheInfo>,
    ): Int {
        val value = acquisition.data ?: CacheInfo(0L, 0, 0L, 0)
        return setAnalysisSnapshotCache(
            handle, value.appCacheBytes, value.appCacheFiles,
            value.externalCacheBytes, value.externalCacheFiles,
            sectionStatus = acquisition.status.snapshotCode,
            failedItems = acquisition.failedItems,
        )
    }

    fun writeAnalysisSnapshotCache(handle: Long, value: CacheInfo): Int =
        writeAnalysisSnapshotCache(handle, AnalysisAcquisition.complete(value))

    fun writeAnalysisSnapshotLargeFiles(
        handle: Long,
        acquisition: AnalysisAcquisition<List<BigFile>>,
    ): Int {
        val rows = acquisition.data.orEmpty()
        return setAnalysisSnapshotLargeFiles(
            handle,
            rows.map { it.uri.toString() }.toTypedArray(),
            rows.map { it.name }.toTypedArray(),
            rows.map { it.path }.toTypedArray(),
            rows.map { it.location }.toTypedArray(),
            rows.map { it.sizeBytes }.toLongArray(),
            rows.map { if (it.isMedia) 1 else 0 }.toIntArray(),
            rows.map { it.modifiedTime }.toLongArray(),
            hasData = acquisition.data != null,
            sectionStatus = acquisition.status.snapshotCode,
            failedItems = acquisition.failedItems,
        )
    }

    fun writeAnalysisSnapshotLargeFiles(handle: Long, rows: List<BigFile>): Int =
        writeAnalysisSnapshotLargeFiles(handle, AnalysisAcquisition.complete(rows))

    fun writeAnalysisSnapshotDownloads(
        handle: Long,
        acquisition: AnalysisAcquisition<DownloadsInfo>,
    ): Int {
        val value = acquisition.data ?: DownloadsInfo(0, 0L, 0L)
        return setAnalysisSnapshotDownloads(
            handle, value.count.toLong(), value.totalBytes, value.oldestTimestampMs,
            hasData = acquisition.data != null,
            sectionStatus = acquisition.status.snapshotCode,
            failedItems = acquisition.failedItems,
        )
    }

    fun writeAnalysisSnapshotDownloads(handle: Long, value: DownloadsInfo): Int =
        writeAnalysisSnapshotDownloads(handle, AnalysisAcquisition.complete(value))

    fun writeAnalysisSnapshotDuplicates(
        handle: Long,
        acquisition: AnalysisAcquisition<List<DuplicateGroup>>,
    ): Int {
        val groups = acquisition.data.orEmpty()
        val files = groups.flatMap { it.files }
        val offsets = IntArray(groups.size + 1)
        var cursor = 0
        groups.forEachIndexed { index, group ->
            cursor += group.files.size
            offsets[index + 1] = cursor
        }
        return setAnalysisSnapshotDuplicates(
            handle,
            groups.map { it.hash }.toTypedArray(),
            groups.map { it.sizeBytes }.toLongArray(),
            groups.map { it.wastedBytes }.toLongArray(),
            offsets,
            files.map { it.uri.toString() }.toTypedArray(),
            files.map { it.name }.toTypedArray(),
            files.map { it.path }.toTypedArray(),
            files.map { it.location }.toTypedArray(),
            files.map { it.sizeBytes }.toLongArray(),
            files.map { if (it.isMedia) 1 else 0 }.toIntArray(),
            files.map { it.modifiedTime }.toLongArray(),
            hasData = acquisition.data != null,
            sectionStatus = acquisition.status.snapshotCode,
            failedItems = acquisition.failedItems,
        )
    }

    fun writeAnalysisSnapshotDuplicates(handle: Long, groups: List<DuplicateGroup>): Int =
        writeAnalysisSnapshotDuplicates(handle, AnalysisAcquisition.complete(groups))

    fun writeAnalysisSnapshotUnusedApps(
        handle: Long,
        acquisition: AnalysisAcquisition<UnusedAppsResult>,
    ): Int {
        val value = acquisition.data ?: UnusedAppsResult(
            emptyList(), insufficientHistory = false, daysOfHistoryAvailable = 365,
        )
        return setAnalysisSnapshotUnusedApps(
            handle,
            value.apps.map { it.packageName }.toTypedArray(),
            value.apps.map { it.label }.toTypedArray(),
            value.apps.map { it.lastUsedMs }.toLongArray(),
            value.insufficientHistory, value.daysOfHistoryAvailable,
            sectionStatus = acquisition.status.snapshotCode,
            failedItems = acquisition.failedItems,
            hasData = acquisition.data != null,
        )
    }

    fun writeAnalysisSnapshotUnusedApps(handle: Long, value: UnusedAppsResult): Int =
        writeAnalysisSnapshotUnusedApps(handle, AnalysisAcquisition.complete(value))

    fun writeAnalysisSnapshotForeignCaches(
        handle: Long,
        acquisition: AnalysisAcquisition<List<ForeignCacheInfo>>,
    ): Int {
        val rows = acquisition.data.orEmpty()
        return setAnalysisSnapshotForeignCaches(
            handle,
            rows.map { it.packageName }.toTypedArray(),
            rows.map { it.label }.toTypedArray(),
            rows.map { it.cacheBytes }.toLongArray(),
            sectionStatus = acquisition.status.snapshotCode,
            failedItems = acquisition.failedItems,
        )
    }

    fun writeAnalysisSnapshotForeignCaches(handle: Long, rows: List<ForeignCacheInfo>): Int =
        writeAnalysisSnapshotForeignCaches(handle, AnalysisAcquisition.complete(rows))

    fun validateAnalysisSnapshot(
        handle: Long,
        result: AnalysisResult,
        generatedAtMs: Long,
        downloadsAcquisition: AnalysisAcquisition<DownloadsInfo> =
            AnalysisAcquisition.complete(result.downloads),
        foreignAcquisition: AnalysisAcquisition<List<ForeignCacheInfo>> =
            AnalysisAcquisition.complete(result.foreignCaches),
        cacheAcquisition: AnalysisAcquisition<CacheInfo> =
            AnalysisAcquisition.complete(result.cache),
        largeFilesAcquisition: AnalysisAcquisition<List<BigFile>> =
            AnalysisAcquisition.complete(result.bigFiles),
        unusedAppsAcquisition: AnalysisAcquisition<UnusedAppsResult> =
            AnalysisAcquisition.complete(result.unusedApps),
        duplicatesAcquisition: AnalysisAcquisition<List<DuplicateGroup>> =
            AnalysisAcquisition.complete(result.duplicateGroups),
    ): LongArray? {
        if (handle <= 0L) return null
        val readback = readAnalysisSnapshot(handle) ?: return null
        if (!readback.matches(
                result, generatedAtMs, downloadsAcquisition, foreignAcquisition,
                cacheAcquisition, largeFilesAcquisition, unusedAppsAcquisition,
                duplicatesAcquisition,
            )
        ) return null
        val summary = analysisSnapshotSummary(handle) ?: return null
        val downloadsAvailable = downloadsAcquisition.status == AnalysisSectionStatus.COMPLETE ||
            downloadsAcquisition.status == AnalysisSectionStatus.PARTIAL
        val foreignRows = foreignAcquisition.data.orEmpty()
        val foreignAvailable = foreignAcquisition.status == AnalysisSectionStatus.COMPLETE ||
            foreignAcquisition.status == AnalysisSectionStatus.PARTIAL
        val cacheAvailable = cacheAcquisition.status == AnalysisSectionStatus.COMPLETE ||
            cacheAcquisition.status == AnalysisSectionStatus.PARTIAL
        val largeFilesAvailable = largeFilesAcquisition.status == AnalysisSectionStatus.COMPLETE ||
            largeFilesAcquisition.status == AnalysisSectionStatus.PARTIAL
        val unusedAppsAvailable = unusedAppsAcquisition.status == AnalysisSectionStatus.COMPLETE ||
            unusedAppsAcquisition.status == AnalysisSectionStatus.PARTIAL
        val duplicatesAvailable = duplicatesAcquisition.status == AnalysisSectionStatus.COMPLETE ||
            duplicatesAcquisition.status == AnalysisSectionStatus.PARTIAL
        val expectedAvailableSections = (if (duplicatesAvailable) 1L else 0L) +
            (if (unusedAppsAvailable) 1L else 0L) +
            (if (cacheAvailable) 1L else 0L) +
            (if (largeFilesAvailable) 1L else 0L) +
            (if (downloadsAvailable) 1L else 0L) +
            (if (foreignAvailable) 1L else 0L)
        val expectedFullyComplete = if (
            cacheAcquisition.status == AnalysisSectionStatus.COMPLETE &&
            largeFilesAcquisition.status == AnalysisSectionStatus.COMPLETE &&
            downloadsAcquisition.status == AnalysisSectionStatus.COMPLETE &&
            duplicatesAcquisition.status == AnalysisSectionStatus.COMPLETE &&
            unusedAppsAcquisition.status == AnalysisSectionStatus.COMPLETE &&
            foreignAcquisition.status == AnalysisSectionStatus.COMPLETE
        ) 1L else 0L
        val expectedRecords = result.bigFiles.size.toLong() +
            (duplicatesAcquisition.data?.sumOf { group -> group.files.size.toLong() } ?: 0L) +
            (unusedAppsAcquisition.data?.apps?.size ?: 0).toLong() + foreignRows.size.toLong()
        if (summary.size != 6 || summary[1] != expectedAvailableSections ||
            summary[2] != expectedFullyComplete || summary[3] != expectedRecords ||
            summary[4] != (if (result.hasAllFilesAccess) 1L else 0L) ||
            summary[5] != (if (result.hasUsageAccess) 1L else 0L)
        ) return null
        return summary
    }

    /**
     * Diagnostic-only deep transfer of the current Kotlin AnalysisResult.
     * The native snapshot is always destroyed after its summary is checked.
     * Kotlin remains the authoritative result and publication source.
     */
    fun validateAnalysisResultTransfer(result: AnalysisResult, generatedAtMs: Long): LongArray? {
        val handle = createAnalysisSnapshot(generatedAtMs)
        if (handle <= 0L) return null
        try {
            fun accepted(status: Int): Boolean = status == STATUS_OK
            if (!accepted(setAnalysisSnapshotPermissions(
                    handle, result.hasAllFilesAccess, result.hasUsageAccess,
                ))) return null

            val cache = result.cache
            if (!accepted(setAnalysisSnapshotCache(
                    handle, cache.appCacheBytes, cache.appCacheFiles,
                    cache.externalCacheBytes, cache.externalCacheFiles,
                ))) return null

            val downloads = result.downloads
            if (!accepted(setAnalysisSnapshotDownloads(
                    handle, downloads.count.toLong(), downloads.totalBytes,
                    downloads.oldestTimestampMs,
                ))) return null

            val large = result.bigFiles
            if (!accepted(setAnalysisSnapshotLargeFiles(
                    handle,
                    large.map { it.uri.toString() }.toTypedArray(),
                    large.map { it.name }.toTypedArray(),
                    large.map { it.path }.toTypedArray(),
                    large.map { it.location }.toTypedArray(),
                    large.map { it.sizeBytes }.toLongArray(),
                    large.map { if (it.isMedia) 1 else 0 }.toIntArray(),
                    large.map { it.modifiedTime }.toLongArray(),
                ))) return null

            val duplicateGroups = result.duplicateGroups
            val duplicateFiles = duplicateGroups.flatMap { it.files }
            val offsets = IntArray(duplicateGroups.size + 1)
            var cursor = 0
            duplicateGroups.forEachIndexed { index, group ->
                cursor += group.files.size
                offsets[index + 1] = cursor
            }
            if (!accepted(setAnalysisSnapshotDuplicates(
                    handle,
                    duplicateGroups.map { it.hash }.toTypedArray(),
                    duplicateGroups.map { it.sizeBytes }.toLongArray(),
                    duplicateGroups.map { it.wastedBytes }.toLongArray(),
                    offsets,
                    duplicateFiles.map { it.uri.toString() }.toTypedArray(),
                    duplicateFiles.map { it.name }.toTypedArray(),
                    duplicateFiles.map { it.path }.toTypedArray(),
                    duplicateFiles.map { it.location }.toTypedArray(),
                    duplicateFiles.map { it.sizeBytes }.toLongArray(),
                    duplicateFiles.map { if (it.isMedia) 1 else 0 }.toIntArray(),
                    duplicateFiles.map { it.modifiedTime }.toLongArray(),
                ))) return null

            val unused = result.unusedApps
            if (!accepted(setAnalysisSnapshotUnusedApps(
                    handle,
                    unused.apps.map { it.packageName }.toTypedArray(),
                    unused.apps.map { it.label }.toTypedArray(),
                    unused.apps.map { it.lastUsedMs }.toLongArray(),
                    unused.insufficientHistory,
                    unused.daysOfHistoryAvailable,
                ))) return null

            val foreign = result.foreignCaches
            if (!accepted(setAnalysisSnapshotForeignCaches(
                    handle,
                    foreign.map { it.packageName }.toTypedArray(),
                    foreign.map { it.label }.toTypedArray(),
                    foreign.map { it.cacheBytes }.toLongArray(),
                ))) return null

            val readback = readAnalysisSnapshot(handle) ?: return null
            if (!readback.matches(
                    result,
                    generatedAtMs,
                    AnalysisAcquisition.complete(result.downloads),
                    AnalysisAcquisition.complete(result.foreignCaches),
                    AnalysisAcquisition.complete(result.cache),
                    AnalysisAcquisition.complete(result.bigFiles),
                    AnalysisAcquisition.complete(result.unusedApps),
                    AnalysisAcquisition.complete(result.duplicateGroups),
                )
            ) return null
            val summary = analysisSnapshotSummary(handle) ?: return null
            val expectedRecords = large.size.toLong() +
                duplicateFiles.size.toLong() +
                unused.apps.size.toLong() +
                foreign.size.toLong()
            if (summary.size != 6 || summary[1] != 6L || summary[2] != 1L ||
                summary[3] != expectedRecords ||
                summary[4] != (if (result.hasAllFilesAccess) 1L else 0L) ||
                summary[5] != (if (result.hasUsageAccess) 1L else 0L)
            ) return null
            return summary
        } finally {
            destroyAnalysisSnapshot(handle)
        }
    }

    // Full Analysis screen lifecycle. Stage IDs follow the exact scanEverything order.
    const val ANALYSIS_SECTION_LARGE_FILES = 1
    const val ANALYSIS_SECTION_DUPLICATES = 3

    const val ANALYSIS_STAGE_OWN_CACHE = 1
    const val ANALYSIS_STAGE_LARGE_FILES = 2
    const val ANALYSIS_STAGE_DOWNLOADS = 3
    const val ANALYSIS_STAGE_DUPLICATES = 4
    const val ANALYSIS_STAGE_UNUSED_APPS = 5
    const val ANALYSIS_STAGE_FOREIGN_CACHES = 6

    fun createAnalysisRun(): Long = nativeCreateAnalysisRun()
    fun beginAnalysisStage(handle: Long, stage: Int): Int =
        if (handle <= 0L || stage !in 1..6) STATUS_INVALID_ARGUMENT
        else nativeBeginAnalysisStage(handle, stage)
    fun completeAnalysisStage(handle: Long, stage: Int): Int =
        if (handle <= 0L || stage !in 1..6) STATUS_INVALID_ARGUMENT
        else nativeCompleteAnalysisStage(handle, stage)
    fun finishAnalysisRun(handle: Long): Int =
        if (handle <= 0L) STATUS_INVALID_HANDLE else nativeFinishAnalysisRun(handle)
    fun failAnalysisRun(handle: Long): Int =
        if (handle <= 0L) STATUS_INVALID_HANDLE else nativeFailAnalysisRun(handle)
    fun cancelAnalysisRun(handle: Long): Int =
        if (handle <= 0L) STATUS_INVALID_HANDLE else nativeCancelAnalysisRun(handle)
    fun analysisRunProgress(handle: Long): LongArray? =
        if (handle <= 0L) null else nativeAnalysisRunProgress(handle)
    fun destroyAnalysisRun(handle: Long): Int =
        if (handle <= 0L) STATUS_INVALID_HANDLE else nativeDestroyAnalysisRun(handle)

    /** Creates a native session, or returns zero if creation failed. */
    fun createSession(): Long = nativeCreateSession()

    /**
     * Creates a session beginning at duplicate verification. The Kotlin host
     * has already completed MediaStore enumeration and candidate preparation.
     */
    fun createVerificationSession(): Long = nativeCreateVerificationSession()

    /**
     * Runs the Rust content verifier over Kotlin's existing candidate groups.
     * Every callback invocation must return a fresh detached descriptor.
     * Any reported failure makes the result incomplete; callers must retain
     * the Kotlin verifier as the authoritative fallback.
     */
    fun verifyDuplicateCandidates(
        handle: Long,
        sizes: LongArray,
        candidates: List<RustNativeCandidateGroup>,
        descriptorProvider: RustNativeDescriptorProvider,
    ): RustNativeVerificationResult? {
        if (handle <= 0L || sizes.any { it < 0L }) return null

        var encodedLength = 1L
        for (candidate in candidates) {
            if (candidate.sizeBytes < 0L || candidate.fileIndices.size < 2) return null
            encodedLength += 2L + candidate.fileIndices.size
            if (candidate.fileIndices.any { it < 0 || it >= sizes.size }) return null
        }
        if (encodedLength > Int.MAX_VALUE.toLong()) return null

        val encodedCandidates = LongArray(encodedLength.toInt())
        encodedCandidates[0] = candidates.size.toLong()
        var cursor = 1
        for (candidate in candidates) {
            encodedCandidates[cursor++] = candidate.sizeBytes
            encodedCandidates[cursor++] = candidate.fileIndices.size.toLong()
            for (index in candidate.fileIndices) {
                encodedCandidates[cursor++] = index.toLong()
            }
        }

        val values = nativeVerifyDuplicateCandidates(
            handle,
            sizes,
            encodedCandidates,
            descriptorProvider,
        ) ?: return null
        if (values.size < 6 || values[0] != 1L) return null

        val status = values[1].toInt()
        val processed = values[2]
        val total = values[3]
        val groupCount = values[4]
        if (
            processed < 0L ||
            total < 0L ||
            groupCount < 0L ||
            groupCount > Int.MAX_VALUE.toLong()
        ) return null

        var position = 5
        val groups = ArrayList<RustNativeVerifiedGroup>(groupCount.toInt())
        repeat(groupCount.toInt()) {
            if (values.size - position < 3) return null
            val sizeBytes = values[position++]
            val wastedBytes = values[position++]
            val indexCount = values[position++]
            if (
                sizeBytes < 0L ||
                wastedBytes < 0L ||
                indexCount < 2L ||
                indexCount > Int.MAX_VALUE.toLong() ||
                indexCount > (values.size - position).toLong()
            ) return null
            val indices = IntArray(indexCount.toInt())
            for (index in indices.indices) {
                val value = values[position++]
                if (value < 0L || value >= sizes.size.toLong()) return null
                indices[index] = value.toInt()
            }
            groups += RustNativeVerifiedGroup(sizeBytes, wastedBytes, indices)
        }

        if (position >= values.size) return null
        val failureCount = values[position++]
        if (
            failureCount < 0L ||
            failureCount > Int.MAX_VALUE.toLong() ||
            failureCount > (values.size - position).toLong() / 3L ||
            position + failureCount.toInt() * 3 != values.size
        ) return null
        repeat(failureCount.toInt()) {
            val fileIndex = values[position++]
            val stage = values[position++]
            val failureStatus = values[position++]
            if (
                fileIndex < 0L ||
                stage !in 1L..2L ||
                failureStatus !in STATUS_OK.toLong()..STATUS_INTERNAL_ERROR.toLong()
            ) return null
            android.util.Log.w(
                "RustNativeBridge",
                "Native verification file failure: index=$fileIndex, " +
                    "stage=$stage (1=fingerprint, 2=fullHash), status=$failureStatus"
            )
        }

        return RustNativeVerificationResult(
            status = status,
            processedOperations = processed,
            totalOperations = total,
            groups = groups,
            failureCount = failureCount.toInt(),
        )
    }

    /** Requests cooperative cancellation without invalidating the handle. */
    fun cancelSession(handle: Long): Int = nativeCancelSession(handle)

    /**
     * Reads one consistent progress snapshot.
     *
     * Returns null when the handle is invalid or JNI could not allocate the
     * result array. The caller must not interpret null as a completed scan.
     */
    fun sessionProgress(handle: Long): RustNativeProgress? {
        val values = nativeSessionProgress(handle) ?: return null
        if (values.size != PROGRESS_FIELD_COUNT) return null
        return RustNativeProgress(
            runId = values[0],
            status = values[1].toInt(),
            stage = values[2].toInt(),
            completedStages = values[3],
            totalStages = values[4],
            processedOperations = values[5],
            totalOperations = values[6],
        )
    }

    /** Removes the handle and requests cancellation of active work. */
    fun destroySession(handle: Long): Int = nativeDestroySession(handle)
}