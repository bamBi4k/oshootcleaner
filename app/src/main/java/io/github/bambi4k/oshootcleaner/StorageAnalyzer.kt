package io.github.bambi4k.oshootcleaner

import android.content.Context
import android.database.Cursor
import android.net.Uri
import android.os.Build
import android.os.Environment
import android.provider.MediaStore
import java.io.File

data class CacheInfo(
    val appCacheBytes: Long,
    val appCacheFiles: Int,
    val externalCacheBytes: Long,
    val externalCacheFiles: Int
) {
    val totalBytes: Long get() = appCacheBytes + externalCacheBytes
    val totalFiles: Int get() = appCacheFiles + externalCacheFiles
}

data class BigFile(
    val uri: Uri,
    val name: String,
    val path: String,
    val sizeBytes: Long,
    val isMedia: Boolean,
    val location: String = "",
    val modifiedTime: Long
)

data class DownloadsInfo(
    val count: Int,
    val totalBytes: Long,
    val oldestTimestampMs: Long
)

data class UnusedAppsResult(
    val apps: List<UnusedApp>,
    val insufficientHistory: Boolean,
    val daysOfHistoryAvailable: Int
)

data class AnalysisResult(
    val cache: CacheInfo,
    val bigFiles: List<BigFile>,
    val downloads: DownloadsInfo,
    val duplicateGroups: List<DuplicateGroup>,
    val unusedApps: UnusedAppsResult,
    val foreignCaches: List<ForeignCacheInfo>,
    val hasAllFilesAccess: Boolean,
    val hasUsageAccess: Boolean,
    /**
     * Validated Rust-owned section and aggregate metadata for this result.
     * Null keeps the Kotlin fallback when native support or parity is unavailable.
     */
    val presentation: RustAnalysisPresentationModel? = null,
    val nativeSnapshotLease: AnalysisSnapshotLease? = null
) {
    /**
     * Null when the Kotlin fallback is active because legacy results do not
     * retain typed acquisition outcomes.
     */
    val availableSectionCount: Int?
        get() = presentation?.availableSections

    /**
     * Null when the Kotlin fallback is active because legacy results do not
     * retain typed acquisition outcomes.
     */
    val fullyComplete: Boolean?
        get() = presentation?.fullyComplete

    /**
     * Uses Rust's validated aggregate when available, otherwise counts the
     * equivalent Kotlin-owned records for the legacy fallback.
     */
    val totalRecordCount: Long
        get() = presentation?.recordCount ?: (
            bigFiles.size.toLong() +
                duplicateGroups.sumOf { it.files.size.toLong() } +
                unusedApps.apps.size.toLong() +
                foreignCaches.size.toLong()
            )
}

/**
 * Keeps the last completed analysis in memory so returning to the tab does
 * not immediately repeat MediaStore queries and duplicate hashing. Cache
 * entries are scope-specific and are invalidated whenever the app marks
 * analysis data stale.
 */
object AnalysisResultCache {
    private const val TTL_MS = 10 * 60 * 1000L

    @Volatile private var cachedScope: DuplicateScope? = null
    @Volatile private var cachedResult: AnalysisResult? = null
    @Volatile private var cachedAtMs: Long = 0L

    @Synchronized
    fun get(scope: DuplicateScope): AnalysisResult? {
        val result = cachedResult ?: return null
        if (cachedScope != scope) {
            invalidate()
            return null
        }
        if (android.os.SystemClock.elapsedRealtime() - cachedAtMs >= TTL_MS) {
            invalidate()
            return null
        }
        return result
    }

    @Synchronized
    fun put(scope: DuplicateScope, result: AnalysisResult) {
        val previous = cachedResult
        if (previous?.nativeSnapshotLease !== result.nativeSnapshotLease) {
            previous?.nativeSnapshotLease?.close()
        }
        cachedScope = scope
        cachedResult = result
        cachedAtMs = android.os.SystemClock.elapsedRealtime()
    }

    @Synchronized
    fun invalidate() {
        cachedResult?.nativeSnapshotLease?.close()
        cachedScope = null
        cachedResult = null
        cachedAtMs = 0L
    }
}

data class DuplicateGroup(
    val hash: String,
    val sizeBytes: Long,
    val files: List<BigFile>
) {
    val wastedBytes: Long get() = sizeBytes * (files.size - 1)
}

data class UnusedApp(
    val packageName: String,
    val label: String,
    val lastUsedMs: Long
)

data class ForeignCacheInfo(
    val packageName: String,
    val label: String,
    val cacheBytes: Long
)

object StorageAnalyzer {

    // ------------------------------------------------------------------
    // Extension fallback list.
    //
    // MediaStore's MIME classification is unreliable on many OEM ROMs and
    // for many formats. When a file has a MIME type that doesn't match
    // image/*, video/*, or audio/* but its extension is in this list,
    // we still include it (subject to the user's scope filter).
    // ------------------------------------------------------------------
    private val MEDIA_EXTENSIONS = listOf(
        // Images
        ".jpg", ".jpeg", ".png", ".webp", ".gif", ".bmp", ".tiff", ".tif",
        ".svg", ".ico", ".heic", ".heif", ".avif",
        // RAW
        ".raw", ".cr2", ".cr3", ".nef", ".nrw", ".arw", ".dng", ".orf", ".rw2",
        // Design
        ".psd", ".xcf",
        // Audio
        ".mp3", ".wav", ".flac", ".aac", ".m4a", ".ogg", ".oga", ".opus",
        ".wma", ".aiff", ".aif", ".alac", ".amr", ".mid", ".midi", ".mka",
        // Video
        ".mp4", ".mkv", ".mov", ".avi", ".wmv", ".flv", ".webm", ".3gp",
        ".m4v", ".mpg", ".mpeg", ".ts", ".m2ts", ".vob", ".rm", ".rmvb"
    )

    private val IMAGE_EXTENSIONS = listOf(
        ".jpg", ".jpeg", ".png", ".webp", ".gif", ".bmp", ".tiff", ".tif",
        ".svg", ".ico", ".heic", ".heif", ".avif", ".raw", ".cr2", ".cr3",
        ".nef", ".nrw", ".arw", ".dng", ".orf", ".rw2", ".psd", ".xcf"
    )
    private val VIDEO_EXTENSIONS = listOf(
        ".mp4", ".mkv", ".mov", ".avi", ".wmv", ".flv", ".webm", ".3gp",
        ".m4v", ".mpg", ".mpeg", ".ts", ".m2ts", ".vob", ".rm", ".rmvb",
        ".asf", ".divx"
    )
    private val AUDIO_EXTENSIONS = listOf(
        ".mp3", ".wav", ".flac", ".aac", ".m4a", ".ogg", ".oga", ".opus",
        ".wma", ".aiff", ".aif", ".alac", ".amr", ".mid", ".midi", ".mka"
    )

    private data class CacheDirectoryStats(
        val bytes: Long = 0L,
        val files: Int = 0,
        val failedItems: Long = 0L,
    )

    private fun dirStats(dir: File?): CacheDirectoryStats {
        if (dir == null) return CacheDirectoryStats()
        return try {
            if (!dir.exists()) return CacheDirectoryStats()
            val children = dir.listFiles()
                ?: return CacheDirectoryStats(failedItems = 1L)
            var bytes = 0L
            var files = 0
            var failedItems = 0L
            for (file in children) {
                try {
                    if (file.isDirectory) {
                        val nested = dirStats(file)
                        bytes += nested.bytes
                        files += nested.files
                        failedItems += nested.failedItems
                    } else {
                        bytes += file.length()
                        files++
                    }
                } catch (_: Exception) {
                    failedItems++
                }
            }
            CacheDirectoryStats(bytes, files, failedItems)
        } catch (_: Exception) {
            CacheDirectoryStats(failedItems = 1L)
        }
    }

    fun ownCache(context: Context): CacheInfo =
        ownCacheAcquisition(context).data ?: CacheInfo(0L, 0, 0L, 0)

    fun ownCacheAcquisition(context: Context): AnalysisAcquisition<CacheInfo> {
        val app = dirStats(context.cacheDir)
        val external = dirStats(context.externalCacheDir)
        val failedItems = app.failedItems + external.failedItems
        val data = CacheInfo(app.bytes, app.files, external.bytes, external.files)
        val outcome = if (failedItems == 0L) {
            AnalysisAcquisition.complete(data)
        } else {
            AnalysisAcquisition.partial(data, failedItems)
        }
        if (BuildConfig.RUST_ANDROID_ENABLED) {
            android.util.Log.i(
                "RustNativeBridge",
                "Own-cache acquisition: status=" + outcome.status + ", files=" + data.totalFiles +
                    ", failedItems=" + outcome.failedItems
            )
        }
        return outcome
    }

    fun hasAllFilesAccess(): Boolean =
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
            Environment.isExternalStorageManager()
        } else false

    /**
     * Returns large files (> [thresholdBytes]) from MediaStore.Files.
     *
     * Applies two filters:
     *   1. MIME type starts with image/, video/, or audio/ — catches
     *      everything MediaStore has classified properly.
     *   2. Display name ends with one of [MEDIA_EXTENSIONS] — catches
     *      everything MediaStore hasn't classified but we still care
     *      about (.svg, .psd, .xcf, .opus, RAW formats, etc.).
     *
     * If [scope] is provided, further filters by the user's media-type
     * selection (images / videos / audio).
     */
    fun bigFiles(
        context: Context,
        thresholdBytes: Long = 100L * 1024 * 1024,
        scope: DuplicateScope? = null
    ): List<BigFile> = bigFilesAcquisition(context, thresholdBytes, scope).data.orEmpty()

    private data class MediaCollectionAcquisition(
        val rows: List<BigFile>,
        val failedItems: Long = 0L,
        val permissionDenied: Boolean = false,
        val failed: Boolean = false,
    )

    fun bigFilesAcquisition(
        context: Context,
        thresholdBytes: Long = 100L * 1024 * 1024,
        scope: DuplicateScope? = null,
    ): AnalysisAcquisition<List<BigFile>> {
        val out = mutableListOf<BigFile>()
        var failedItems = 0L
        var permissionDenied = false
        var failed = false

        fun collect(collection: Uri, isMediaType: Boolean) {
            val part = queryMediaCollection(context, collection, thresholdBytes, isMediaType)
            out += part.rows
            failedItems += part.failedItems
            permissionDenied = permissionDenied || part.permissionDenied
            failed = failed || part.failed
        }

        // Query each collection separately so Android 13+'s permission
        // model exposes the correct files.
        if (scope == null || scope.includeImages) {
            collect(MediaStore.Images.Media.EXTERNAL_CONTENT_URI, isMediaType = true)
        }
        if (scope == null || scope.includeVideos) {
            collect(MediaStore.Video.Media.EXTERNAL_CONTENT_URI, isMediaType = true)
        }
        if (scope == null || scope.includeAudio) {
            collect(MediaStore.Audio.Media.EXTERNAL_CONTENT_URI, isMediaType = false)
        }

        // Filter by storage volume scope if provided
        val filtered = if (scope != null && (scope.includeInternal || scope.includeSdCard)) {
            out.filter { file ->
                val loc = file.location.lowercase()
                val isSdCard = loc.contains("/sdcard/") || loc.contains("/external/")
                val isInternal = !isSdCard
                (scope.includeInternal && isInternal) || (scope.includeSdCard && isSdCard)
            }
        } else {
            out
        }

        val kotlinResult = filtered.distinctBy { it.uri }.sortedByDescending { it.sizeBytes }
        var rustResult: List<BigFile>? = null

        // Kotlin independently computes the expected projection. Rust's
        // original indices are consumed only after exact parity validation.
        if (BuildConfig.RUST_ANDROID_ENABLED) {
            val firstIndexByUri = HashMap<Uri, Int>(out.size)
            out.forEachIndexed { index, file ->
                firstIndexByUri.putIfAbsent(file.uri, index)
            }
            val expectedIndices = result.mapNotNull { firstIndexByUri[it.uri] }.toIntArray()
            val applyLegacyVolumeScope =
                scope != null && (scope.includeInternal || scope.includeSdCard)
            val includeInternal = !applyLegacyVolumeScope || scope!!.includeInternal
            val includeSdCard = !applyLegacyVolumeScope || scope!!.includeSdCard
            val volumeCodes = out.map { file ->
                val location = file.location.lowercase()
                if (location.contains("/sdcard/") || location.contains("/external/")) 1 else 0
            }.toIntArray()

            val rustIndices = try {
                RustNativeBridge.filterLargeFiles(
                    uris = out.map { it.uri.toString() }.toTypedArray(),
                    locations = out.map { it.location }.toTypedArray(),
                    sizes = out.map { it.sizeBytes }.toLongArray(),
                    volumeCodes = volumeCodes,
                    thresholdBytes = thresholdBytes,
                    includeInternal = includeInternal,
                    includeSdCard = includeSdCard,
                )
            } catch (error: Throwable) {
                android.util.Log.w(
                    "RustNativeBridge",
                    "Large-file metadata diagnostic unavailable: ${error.javaClass.simpleName}"
                )
                null
            }

            val matches = rustIndices != null &&
                rustIndices.contentEquals(expectedIndices) &&
                rustIndices.all { it in out.indices }
            if (matches && rustIndices != null) {
                rustResult = rustIndices.map { out[it] }
            }
            if (!matches) {
                android.util.Log.w(
                    "RustNativeBridge",
                    "Large-file aggregation parity FAILED: kotlin=${expectedIndices.size}, " +
                        "rust=${rustIndices?.size ?: -1}, consumed=0"
                )
            } else {
                android.util.Log.i(
                    "RustNativeBridge",
                    "Large-file aggregation parity PASSED: input=${out.size}, " +
                        "selected=${rustIndices!!.size}, consumed=1"
                )
            }
        }

        val result = rustResult ?: kotlinResult
        val outcome = when {
            failedItems > 0L || failed || permissionDenied -> {
                if (out.isEmpty() && permissionDenied && !failed && failedItems == 0L) {
                    AnalysisAcquisition.permissionDenied()
                } else if (out.isEmpty() && failed && failedItems == 0L && !permissionDenied) {
                    AnalysisAcquisition.failed()
                } else {
                    AnalysisAcquisition.partial(result, maxOf(1L, failedItems))
                }
            }
            else -> AnalysisAcquisition.complete(result)
        }
        if (BuildConfig.RUST_ANDROID_ENABLED) {
            android.util.Log.i(
                "RustNativeBridge",
                "Large-file acquisition: status=" + outcome.status + ", rows=" + result.size +
                    ", failedItems=" + outcome.failedItems
            )
        }
        return outcome
    }

    private fun queryMediaCollection(
        context: Context,
        collection: Uri,
        thresholdBytes: Long,
        isMediaType: Boolean
    ): MediaCollectionAcquisition {
        val out = mutableListOf<BigFile>()
        var failedItems = 0L
        var permissionDenied = false
        var failed = false

        val projection = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
            arrayOf(
                MediaStore.MediaColumns._ID,
                MediaStore.MediaColumns.DISPLAY_NAME,
                MediaStore.MediaColumns.SIZE,
                MediaStore.MediaColumns.RELATIVE_PATH
            )
        } else {
            @Suppress("DEPRECATION")
            arrayOf(
                MediaStore.MediaColumns._ID,
                MediaStore.MediaColumns.DISPLAY_NAME,
                MediaStore.MediaColumns.SIZE,
                MediaStore.MediaColumns.DATA
            )
        }

        val selection = "${MediaStore.MediaColumns.SIZE} >= ?"
        val args = arrayOf(thresholdBytes.toString())
        val sort = "${MediaStore.MediaColumns.SIZE} DESC"

        try {
            val cursor = context.contentResolver.query(collection, projection, selection, args, sort)
            if (cursor == null) {
                failed = true
            } else cursor.use { c ->
                val idCol = c.getColumnIndexOrThrow(MediaStore.MediaColumns._ID)
                val nameCol = c.getColumnIndexOrThrow(MediaStore.MediaColumns.DISPLAY_NAME)
                val sizeCol = c.getColumnIndexOrThrow(MediaStore.MediaColumns.SIZE)

                while (true) {
                    val hasNext = try {
                        c.moveToNext()
                    } catch (_: SecurityException) {
                        permissionDenied = true
                        break
                    } catch (_: Exception) {
                        failedItems++
                        break
                    }
                    if (!hasNext) break
                    try {
                        val id = c.getLong(idCol)
                        val uri = Uri.withAppendedPath(collection, id.toString())
                        val reported = c.getLong(sizeCol)
                        val real = if (reported > 0L) reported else resolveSize(context, uri)
                        if (real < thresholdBytes) continue
                        val name = c.getString(nameCol)
                        if (name == null) {
                            failedItems++
                            continue
                        }
                        out += BigFile(
                            uri = uri,
                            name = name,
                            path = uri.toString(),
                            sizeBytes = real,
                            isMedia = isMediaType,
                            location = extractLocation(c),
                            modifiedTime = System.currentTimeMillis()
                        )
                    } catch (_: SecurityException) {
                        failedItems++
                    } catch (_: Exception) {
                        failedItems++
                    }
                }
            }
        } catch (_: SecurityException) {
            permissionDenied = true
        } catch (_: Exception) {
            failed = true
        }

        return MediaCollectionAcquisition(out, failedItems, permissionDenied, failed)
    }

    fun downloadsInfo(context: Context): DownloadsInfo =
        downloadsInfoAcquisition(context).data ?: DownloadsInfo(0, 0L, 0L)

    fun downloadsInfoAcquisition(context: Context): AnalysisAcquisition<DownloadsInfo> {
        fun logged(outcome: AnalysisAcquisition<DownloadsInfo>) = outcome.also {
            if (BuildConfig.RUST_ANDROID_ENABLED) {
                android.util.Log.i(
                    "RustNativeBridge",
                    "Download acquisition: status=${it.status}, rows=${it.data?.count ?: -1}, " +
                        "failedItems=${it.failedItems}"
                )
            }
        }

        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.Q) {
            return logged(AnalysisAcquisition.unsupported())
        }

        val uri = MediaStore.Downloads.EXTERNAL_CONTENT_URI
        val projection = arrayOf(
            MediaStore.Downloads.SIZE,
            MediaStore.Downloads.DATE_ADDED
        )
        var count = 0
        var total = 0L
        var oldest = Long.MAX_VALUE
        var failedItems = 0L
        val diagnosticRows = if (BuildConfig.RUST_ANDROID_ENABLED) {
            ArrayList<Pair<Long, Long>>()
        } else null

        try {
            val cursor = context.contentResolver.query(uri, projection, null, null, null)
                ?: return logged(AnalysisAcquisition.failed())
            cursor.use { c ->
                val sizeCol = c.getColumnIndexOrThrow(MediaStore.Downloads.SIZE)
                val dateCol = c.getColumnIndexOrThrow(MediaStore.Downloads.DATE_ADDED)
                while (true) {
                    val hasNext = try {
                        c.moveToNext()
                    } catch (error: SecurityException) {
                        if (count > 0 || failedItems > 0L) {
                            failedItems++
                            break
                        }
                        return logged(AnalysisAcquisition.permissionDenied())
                    } catch (_: Exception) {
                        if (count > 0 || failedItems > 0L) failedItems++
                        else return logged(AnalysisAcquisition.failed())
                        break
                    }
                    if (!hasNext) break

                    try {
                        val size = c.getLong(sizeCol)
                        val dateAddedSeconds = c.getLong(dateCol)
                        val timestampMs = dateAddedSeconds * 1000L
                        count++
                        total += size
                        if (timestampMs < oldest) oldest = timestampMs
                        diagnosticRows?.add(size to dateAddedSeconds)
                    } catch (_: Exception) {
                        failedItems++
                    }
                }
            }
        } catch (error: SecurityException) {
            return logged(AnalysisAcquisition.permissionDenied())
        } catch (_: Exception) {
            if (count == 0 && failedItems == 0L) return logged(AnalysisAcquisition.failed())
            failedItems++
        }

        val kotlinResult = DownloadsInfo(
            count = count,
            totalBytes = total,
            oldestTimestampMs = if (oldest == Long.MAX_VALUE) 0L else oldest
        )
        var rustResult: DownloadsInfo? = null

        // Kotlin independently calculates the expected values for parity.
        // Rust is consumed only when every input and aggregate is representable
        // without changing the existing Kotlin arithmetic semantics.
        diagnosticRows?.let { rows ->
            val sizes = LongArray(rows.size)
            val timestampsMs = LongArray(rows.size)
            var safeTotal = 0L
            var safeInput = true
            rows.forEachIndexed { index, (size, seconds) ->
                if (size < 0L || seconds < 0L || seconds > Long.MAX_VALUE / 1000L) {
                    safeInput = false
                } else {
                    sizes[index] = size
                    timestampsMs[index] = seconds * 1000L
                    safeTotal = try {
                        Math.addExact(safeTotal, size)
                    } catch (_: ArithmeticException) {
                        safeInput = false
                        safeTotal
                    }
                }
            }
            if (safeInput) {
                val rust = try {
                    RustNativeBridge.summarizeDownloads(sizes, timestampsMs)
                } catch (error: Throwable) {
                    android.util.Log.w(
                        "RustNativeBridge",
                        "Download aggregation unavailable: ${error.javaClass.simpleName}"
                    )
                    null
                }
                val expected = longArrayOf(
                    kotlinResult.count.toLong(),
                    kotlinResult.totalBytes,
                    kotlinResult.oldestTimestampMs
                )
                if (rust == null || !rust.contentEquals(expected)) {
                    android.util.Log.w(
                        "RustNativeBridge",
                        "Download aggregation parity FAILED: kotlin=${expected.contentToString()}, " +
                            "rust=${rust?.contentToString() ?: "unavailable"}, consumed=0"
                    )
                } else {
                    val validatedRustResult = DownloadsInfo(
                        count = rust[0].toInt(),
                        totalBytes = rust[1],
                        oldestTimestampMs = rust[2]
                    )
                    rustResult = validatedRustResult
                    android.util.Log.i(
                        "RustNativeBridge",
                        "Download aggregation parity PASSED: rows=${rows.size}, " +
                            "totalBytes=${validatedRustResult.totalBytes}, consumed=1"
                    )
                }
            } else {
                android.util.Log.i(
                    "RustNativeBridge",
                    "Download aggregation fallback: source=KOTLIN, reason=input_outside_safe_contract"
                )
            }
        }

        val result = rustResult ?: kotlinResult
        val acquisition = if (failedItems == 0L) {
            AnalysisAcquisition.complete(result)
        } else {
            AnalysisAcquisition.partial(result, failedItems)
        }
        return logged(acquisition)
    }

    fun foreignCaches(
        context: Context,
        minBytes: Long = 50L * 1024 * 1024
    ): List<ForeignCacheInfo> =
        foreignCachesAcquisition(context, minBytes).data.orEmpty()

    fun foreignCachesAcquisition(
        context: Context,
        minBytes: Long = 50L * 1024 * 1024
    ): AnalysisAcquisition<List<ForeignCacheInfo>> {
        val availabilityCode = when {
            Build.VERSION.SDK_INT < Build.VERSION_CODES.O -> 2
            !StorageBreakdownManager.hasUsageAccess(context) -> 1
            else -> 0
        }
        if (availabilityCode != 0) {
            if (BuildConfig.RUST_ANDROID_ENABLED) {
                val native = RustNativeBridge.findForeignCaches(
                    packageNames = emptyArray(),
                    labels = emptyArray(),
                    cacheBytes = LongArray(0),
                    isSelf = IntArray(0),
                    labelAvailable = IntArray(0),
                    availabilityCode = availabilityCode,
                    minCacheBytes = minBytes,
                )
                android.util.Log.i(
                    "RustNativeBridge",
                    when {
                        native == null -> "Foreign-cache diagnostic unavailable: availability=$availabilityCode"
                        availabilityCode == 1 -> "Foreign-cache availability parity PASSED: Usage Access denied"
                        else -> "Foreign-cache availability parity PASSED: unsupported Android version"
                    }
                )
            }
            return if (availabilityCode == 1) {
                AnalysisAcquisition.permissionDenied()
            } else {
                AnalysisAcquisition.unsupported()
            }
        }

        val sm = context.getSystemService(Context.STORAGE_STATS_SERVICE)
                as android.app.usage.StorageStatsManager
        val stm = context.getSystemService(Context.STORAGE_SERVICE)
                as android.os.storage.StorageManager
        val pm = context.packageManager
        val uuidStr = stm.primaryStorageVolume.uuid
        val uuid: java.util.UUID = if (uuidStr == null) {
            java.util.UUID(0L, 0L)
        } else {
            java.util.UUID.fromString(uuidStr)
        }

        val installedApps = pm.getInstalledApplications(0)
        val out = mutableListOf<ForeignCacheInfo>()
        val diagnosticPackageNames = Array(installedApps.size) { "" }
        val diagnosticLabels = Array(installedApps.size) { "" }
        val diagnosticCacheBytes = LongArray(installedApps.size) { -1L }
        val diagnosticIsSelf = IntArray(installedApps.size)
        val diagnosticLabelAvailable = IntArray(installedApps.size)
        var rustComparable = true
        var unavailableStatsCount = 0
        var failedItems = 0L

        for ((index, app) in installedApps.withIndex()) {
            val isSelf = app.packageName == context.packageName
            diagnosticPackageNames[index] = app.packageName
            diagnosticLabels[index] = app.packageName
            diagnosticIsSelf[index] = if (isSelf) 1 else 0
            if (isSelf) continue

            val cacheBytes = try {
                sm.queryStatsForUid(uuid, app.uid).cacheBytes
            } catch (_: Exception) {
                null
            }
            if (cacheBytes == null) {
                diagnosticCacheBytes[index] = -1L
                unavailableStatsCount++
                failedItems++
                continue
            }
            if (cacheBytes < 0L) {
                rustComparable = false
                failedItems++
                continue
            }
            diagnosticCacheBytes[index] = cacheBytes
            if (cacheBytes < minBytes) continue

            try {
                val label = pm.getApplicationLabel(app).toString()
                diagnosticLabels[index] = label
                diagnosticLabelAvailable[index] = 1
                out += ForeignCacheInfo(
                    packageName = app.packageName,
                    label = label,
                    cacheBytes = cacheBytes
                )
            } catch (_: Exception) {
                // Kotlin's existing behavior omits a qualifying row if its label cannot be resolved.
                diagnosticLabelAvailable[index] = 0
                failedItems++
            }
        }

        val sorted = out.sortedByDescending { it.cacheBytes }
        var rustSorted: List<ForeignCacheInfo>? = null
        if (BuildConfig.RUST_ANDROID_ENABLED && rustComparable && minBytes >= 0L) {
            val native = try {
                RustNativeBridge.findForeignCaches(
                    packageNames = diagnosticPackageNames,
                    labels = diagnosticLabels,
                    cacheBytes = diagnosticCacheBytes,
                    isSelf = diagnosticIsSelf,
                    labelAvailable = diagnosticLabelAvailable,
                    availabilityCode = 0,
                    minCacheBytes = minBytes,
                )
            } catch (error: Throwable) {
                android.util.Log.w(
                    "RustNativeBridge",
                    "Foreign-cache aggregation unavailable: ${error.javaClass.simpleName}"
                )
                null
            }

            val matches = native != null &&
                native[1] == unavailableStatsCount.toLong() &&
                native[2].toInt() == sorted.size &&
                sorted.indices.all { row ->
                    val offset = 3 + row * 2
                    val originalIndex = native[offset].toInt()
                    originalIndex in installedApps.indices &&
                        diagnosticPackageNames[originalIndex] == sorted[row].packageName &&
                        diagnosticLabels[originalIndex] == sorted[row].label &&
                        native[offset + 1] == sorted[row].cacheBytes
                }
            if (matches && native != null) {
                rustSorted = List(native[2].toInt()) { row ->
                    val offset = 3 + row * 2
                    val originalIndex = native[offset].toInt()
                    ForeignCacheInfo(
                        packageName = diagnosticPackageNames[originalIndex],
                        label = diagnosticLabels[originalIndex],
                        cacheBytes = native[offset + 1],
                    )
                }
            }
            val unavailableStats = native?.getOrNull(1) ?: -1L
            android.util.Log.i(
                "RustNativeBridge",
                if (matches) {
                    "Foreign-cache aggregation parity PASSED: installed=${installedApps.size}, entries=${sorted.size}, " +
                        "unavailableStats=$unavailableStats, consumed=1"
                } else {
                    "Foreign-cache aggregation parity FAILED: installed=${installedApps.size}, kotlinEntries=${sorted.size}, " +
                        "nativeEntries=${native?.getOrNull(2) ?: -1L}, consumed=0"
                }
            )
        } else if (BuildConfig.RUST_ANDROID_ENABLED) {
            android.util.Log.w(
                "RustNativeBridge",
                if (minBytes < 0L) {
                    "Foreign-cache aggregation skipped: negative threshold is outside the Rust contract"
                } else {
                    "Foreign-cache aggregation skipped: negative StorageStats cache value"
                }
            )
        }

        val result = rustSorted ?: sorted
        return if (failedItems == 0L) {
            AnalysisAcquisition.complete(result)
        } else {
            AnalysisAcquisition.partial(result, failedItems)
        }
    }

    /**
     * Extracts a human-readable folder path from a MediaStore cursor row.
     * Android 10+: MediaStore.MediaColumns.RELATIVE_PATH gives the folder
     * relative to the storage root (e.g. "Download/"). Android 9-:
     * MediaStore.MediaColumns.DATA gives the full path; we trim it to the
     * folder.
     *
     * The returned string is prefixed with /sdcard/ for familiarity.
     */
    internal fun extractLocation(c: Cursor): String {
        return if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
            val relIdx = c.getColumnIndex(MediaStore.MediaColumns.RELATIVE_PATH)
            if (relIdx < 0) return ""
            val rel = c.getString(relIdx) ?: return ""
            "/sdcard/$rel"
        } else {
            @Suppress("DEPRECATION")
            val dataIdx = c.getColumnIndex(MediaStore.MediaColumns.DATA)
            if (dataIdx < 0) return ""
            @Suppress("DEPRECATION")
            val full = c.getString(dataIdx) ?: return ""
            val dir = full.substringBeforeLast('/', "")
            if (dir.isEmpty()) "" else dir + "/"
        }
    }

    private fun resolveSize(context: Context, uri: Uri): Long {
        return try {
            context.contentResolver.openAssetFileDescriptor(uri, "r")?.use { fd ->
                fd.length.takeIf { it > 0 } ?: 0L
            } ?: 0L
        } catch (_: Exception) {
            0L
        }
    }
}