package io.github.bambi4k.oshootcleaner

import android.content.Context
import android.net.Uri
import android.os.Build
import android.os.Environment
import android.provider.MediaStore
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.async
import kotlinx.coroutines.awaitAll
import kotlinx.coroutines.coroutineScope
import kotlinx.coroutines.withContext
import kotlinx.coroutines.currentCoroutineContext
import java.io.File
import java.io.FileInputStream
import java.io.InputStream
import java.security.MessageDigest

/**
 * Fast, accurate duplicate finder.
 *
 * Pipeline:
 *  1. ONE MediaStore query per storage volume (internal + SD).
 *  2. Lossless size pre-filter in memory.
 *  3. Name normalization (copy markers stripped).
 *  4. Candidate groups = same size + same normalized base name.
 *  5. Content verification:
 *       - files ≤ 128 KB: SHA-256 of full content.
 *       - files > 128 KB: SHA-256 of head 64 KB + tail 64 KB (cheap).
 *       - survivors > 128 KB: full SHA-256 to guarantee byte accuracy.
 *     Files failing verification are NOT grouped.
 *
 * System/app asset paths are excluded at candidate time (Samsung/Music,
 * Ringtones, Notifications, Alarms, Android/media, Android/data, Android/obb,
 * Games, System, preload, hidden folders).
 *
 * Only true duplicates are reported. Same-name / different-size files
 * (version history) are NOT considered duplicates.
 */
object DuplicateFinder {

    private const val EXTERNAL_PRIMARY = "external_primary"
    private const val MIN_DUPLICATE_SIZE = 64L
    private const val DIRECTORY_MIME = "vnd.android.document/directory"
    private const val PROGRESS_EVERY = 2000
    private const val MAX_SIZE_RESOLVES = 400

    private const val FINGERPRINT_BYTES = 64 * 1024
    private const val IO_BUFFER = 128 * 1024

    private val maxParallel: Int
        get() = Runtime.getRuntime().availableProcessors().coerceIn(2, 4)

    private const val EMPTY_SHA256 =
        "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"

    private const val COPY_WORDS =
        "copy|copie|kopie|kopia|kopi|kopio|kopya|copia|cópia|másolat|" +
                "копия|копія|副本|复制|複製|コピー|사본|αντίγραφο|עותק"
    private const val OF_WORDS = "of|von|de|di|van|av|af"

    private val SUFFIX_COPY = Regex("""[\s._-]+(?:$COPY_WORDS)(?:[\s._-]*\(?\d{1,3}\)?)?$""")
    private val SUFFIX_NUM = Regex("""\s*[(\[]\d{1,3}[)\]]$""")
    private val PREFIX_COPY =
        Regex("""^(?:$COPY_WORDS)(?:\s*\(\d{1,3}\)|\s+\d{1,3})?(?:\s+(?:$OF_WORDS))?\s+""")
    private val SUFFIX_WEAK = Regex("""[-_]\d{1,2}$""")

    private class Entry(
        var file: BigFile,
        val canonicalKey: String,
        val lowerName: String,
        val stem: String,
        val ext: String,
        val baseStrong: String,
        val baseWeak: String,
        val rank: Int
    ) {
        val hasMarker: Boolean get() = baseWeak != stem
        val strongKey: String get() = "${file.sizeBytes}|$baseStrong|$ext"
        val weakKey: String get() = "${file.sizeBytes}|$baseWeak|$ext"
    }

    private data class VolumeEnumeration(val volumes: List<String>, val failedItems: Long = 0L, val permissionDenied: Boolean = false)
    private data class QueryOutcome(val successful: Boolean, val failedItems: Long = 0L, val permissionDenied: Boolean = false)
    private data class VerificationOutcome(val groups: List<List<Entry>>, val failedItems: Long)
    private data class FingerprintOutcome(val value: String?, val failed: Boolean)

    suspend fun findDuplicates(
        context: Context,
        scope: DuplicateScope = DuplicateScope.DEFAULT,
        onProgress: (scanned: Int, total: Int) -> Unit = { _, _ -> }
    ): List<DuplicateGroup> = findDuplicatesAcquisition(context, scope, onProgress).data.orEmpty()

    suspend fun findDuplicatesAcquisition(
        context: Context,
        scope: DuplicateScope = DuplicateScope.DEFAULT,
        onProgress: (scanned: Int, total: Int) -> Unit = { _, _ -> }
    ): AnalysisAcquisition<List<DuplicateGroup>> =
        findDuplicatesAcquisitionInternal(context, scope, onProgress, null)

    internal suspend fun findDuplicatesAcquisitionWithDescriptorProviderForTest(
        context: Context,
        scope: DuplicateScope,
        descriptorProvider: (Int, Uri) -> Int,
    ): AnalysisAcquisition<List<DuplicateGroup>> =
        findDuplicatesAcquisitionInternal(context, scope, { _, _ -> }, descriptorProvider)

    private suspend fun findDuplicatesAcquisitionInternal(
        context: Context,
        scope: DuplicateScope,
        onProgress: (scanned: Int, total: Int) -> Unit,
        nativeDescriptorProviderOverride: ((Int, Uri) -> Int)?,
    ): AnalysisAcquisition<List<DuplicateGroup>> {
        if (!scope.includeInternal && !scope.includeSdCard) {
            onProgress(0, 0)
            return AnalysisAcquisition.complete(emptyList())
        }

        val minSize = maxOf(scope.minSizeBytes, MIN_DUPLICATE_SIZE)
        val entries = mutableListOf<Entry>()
        var scanned = 0
        var knownTotal = 0
        var failedItems = 0L
        var permissionDenied = false
        var successfulQueries = 0

        val volumeEnumeration = getVolumes(context)
        failedItems += volumeEnumeration.failedItems
        permissionDenied = volumeEnumeration.permissionDenied

        for (volume in volumeEnumeration.volumes) {
            val isPrimary = volume == EXTERNAL_PRIMARY || volume == "external"
            if ((isPrimary && !scope.includeInternal) || (!isPrimary && !scope.includeSdCard)) continue
            val collection = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
                MediaStore.Files.getContentUri(volume)
            } else {
                MediaStore.Files.getContentUri("external")
            }
            val outcome = queryVolume(
                context, collection, volume, scope, minSize, entries,
                onStart = { count ->
                    knownTotal += count
                    onProgress(scanned, knownTotal)
                },
                onRow = {
                    scanned++
                    if (scanned % PROGRESS_EVERY == 0) onProgress(scanned, knownTotal)
                }
            )
            if (outcome.successful) successfulQueries++
            failedItems += outcome.failedItems
            permissionDenied = permissionDenied || outcome.permissionDenied
        }
        onProgress(knownTotal, knownTotal)

        val unique = entries.distinctBy { it.canonicalKey }
        failedItems += resolveZeroSizes(context, unique)
        val sized = unique.filter { it.file.sizeBytes >= minSize }
        if (BuildConfig.RUST_ANDROID_ENABLED) {
            android.util.Log.i("RustNativeBridge", "Real MediaStore candidate snapshot: files=" + sized.size + ", minSizeBytes=" + minSize)
        }
        if (sized.size < 2) {
            if (BuildConfig.RUST_ANDROID_ENABLED) {
                android.util.Log.i("RustNativeBridge", "Skipping real MediaStore candidate parity: fewer than 2 eligible files")
            }
            return duplicateAcquisition(emptyList(), failedItems, permissionDenied, successfulQueries)
        }

        val strongMap = LinkedHashMap<String, MutableList<Entry>>()
        for (entry in sized) strongMap.getOrPut(entry.strongKey) { mutableListOf() }.add(entry)
        for (entry in sized) {
            if (entry.baseWeak == entry.baseStrong) continue
            val target = strongMap[entry.weakKey] ?: continue
            if (target.none { it.stem == entry.baseWeak }) continue
            strongMap[entry.strongKey]?.remove(entry)
            target.add(entry)
        }

        val candidateGroups = strongMap.values.filter { it.size >= 2 }
        if (BuildConfig.RUST_ANDROID_ENABLED) logNativeCandidateParity(sized, candidateGroups, minSize)
        val nativeVerified = if (BuildConfig.RUST_ANDROID_ENABLED) {
            verifyContentWithRust(context, sized, candidateGroups, nativeDescriptorProviderOverride)
        } else null

        val verification = verifyContent(context, candidateGroups)
        failedItems += verification.failedItems
        val nativeParityPassed = nativeVerified?.let {
            logNativeContentParity(sized, verification.groups, it)
        } == true

        val rustGroups = if (nativeParityPassed && verification.failedItems == 0L) {
            nativeVerified!!.map { group ->
                val members = group.fileIndices.map { index -> sized[index] }
                DuplicateGroup(
                    hash = "fp:${members.first().strongKey}",
                    sizeBytes = group.sizeBytes,
                    files = members.map { it.file },
                )
            }
        } else null

        val kotlinGroups = verification.groups.mapNotNull { members ->
            if (members.size < 2) null else exactGroup(members)
        }.sortedWith(compareByDescending<DuplicateGroup> { it.wastedBytes }.thenByDescending { it.sizeBytes })
        val groups = rustGroups ?: kotlinGroups
        if (BuildConfig.RUST_ANDROID_ENABLED && nativeVerified != null) {
            android.util.Log.i(
                "RustNativeBridge",
                "Duplicate content result source: source=" +
                    if (rustGroups != null) "RUST" else "KOTLIN"
            )
        }
        return duplicateAcquisition(groups, failedItems, permissionDenied, successfulQueries)
    }

    private fun duplicateAcquisition(
        groups: List<DuplicateGroup>,
        failedItems: Long,
        permissionDenied: Boolean,
        successfulQueries: Int,
    ): AnalysisAcquisition<List<DuplicateGroup>> {
        if (failedItems == 0L) return AnalysisAcquisition.complete(groups)
        if (successfulQueries == 0 && permissionDenied) return AnalysisAcquisition.permissionDenied()
        if (successfulQueries == 0) return AnalysisAcquisition.failed()
        return AnalysisAcquisition.partial(groups, failedItems)
    }

    /**
     * Compares Rust candidate groups with Kotlin's grouping using the same
     * filtered MediaStore snapshot. Kotlin remains the fallback if parity fails.
     */
    private fun logNativeCandidateParity(
        entries: List<Entry>,
        kotlinGroups: List<List<Entry>>,
        minSize: Long
    ) {
        try {
            val nativeGroups = RustNativeBridge.buildDuplicateCandidates(
                canonicalKeys = entries.map { it.canonicalKey }.toTypedArray(),
                displayNames = entries.map { it.file.name }.toTypedArray(),
                locations = entries.map { it.file.location }.toTypedArray(),
                sizes = entries.map { it.file.sizeBytes }.toLongArray(),
                modifiedTimes = entries.map { it.file.modifiedTime }.toLongArray(),
                minimumSizeBytes = minSize
            )
            if (nativeGroups == null) {
                android.util.Log.e(
                    "RustNativeBridge",
                    "Real MediaStore candidate parity FAILED: native bridge returned null"
                )
                return
            }

            val indexByCanonicalKey = entries.mapIndexed { index, entry ->
                entry.canonicalKey to index
            }.toMap()

            fun signature(sizeBytes: Long, indices: List<Int>): String =
                sizeBytes.toString() + ":" + indices.sorted().joinToString(",")

            val kotlinSignatures = kotlinGroups.map { group ->
                signature(
                    group.first().file.sizeBytes,
                    group.mapNotNull { indexByCanonicalKey[it.canonicalKey] }
                )
            }.sorted()
            val nativeSignatures = nativeGroups.map { group ->
                signature(group.sizeBytes, group.fileIndices.toList())
            }.sorted()

            if (kotlinSignatures == nativeSignatures) {
                android.util.Log.i(
                    "RustNativeBridge",
                    "Real MediaStore candidate parity PASSED: files=" +
                        entries.size + ", groups=" + nativeGroups.size
                )
            } else {
                val kotlinOnly = kotlinSignatures.toSet() - nativeSignatures.toSet()
                val nativeOnly = nativeSignatures.toSet() - kotlinSignatures.toSet()
                android.util.Log.e(
                    "RustNativeBridge",
                    "Real MediaStore candidate parity FAILED: files=" +
                        entries.size + ", kotlinGroups=" + kotlinSignatures.size +
                        ", rustGroups=" + nativeSignatures.size +
                        ", kotlinOnly=" + kotlinOnly.take(5) +
                        ", rustOnly=" + nativeOnly.take(5)
                )
            }
        } catch (error: Throwable) {
            android.util.Log.e(
                "RustNativeBridge",
                "Real MediaStore candidate parity FAILED with exception",
                error
            )
        }
    }
    /**
     * Runs the Rust verifier as a diagnostic against Kotlin's candidate groups.
     * Kotlin remains authoritative until real-device content parity is proven.
     * A failed descriptor open/read/seek invalidates the entire native result.
     */
    private suspend fun verifyContentWithRust(
        context: Context,
        entries: List<Entry>,
        candidateGroups: List<List<Entry>>,
        nativeDescriptorProviderOverride: ((Int, Uri) -> Int)?,
    ): List<RustNativeVerifiedGroup>? = withContext(Dispatchers.IO) {
        if (candidateGroups.isEmpty()) return@withContext emptyList()

        val indexByCanonicalKey = entries.mapIndexed { index, entry ->
            entry.canonicalKey to index
        }.toMap()
        val nativeCandidates = candidateGroups.map { group ->
            val indices = group.mapNotNull { indexByCanonicalKey[it.canonicalKey] }
            if (indices.size != group.size) return@withContext null
            RustNativeCandidateGroup(
                sizeBytes = group.first().file.sizeBytes,
                fileIndices = indices.toIntArray()
            )
        }

        val handle = try {
            RustNativeBridge.createVerificationSession()
        } catch (cancelled: CancellationException) {
            throw cancelled
        } catch (_: Throwable) {
            0L
        }
        if (handle <= 0L) return@withContext null

        // Use the same cancellation bridge exercised by the instrumentation test.
        val coroutineJob = currentCoroutineContext()[kotlinx.coroutines.Job]
        val cancellationHandle = registerNativeSessionCancellation(
            coroutineJob,
            handle,
        )

        try {
            val result = RustNativeBridge.verifyDuplicateCandidates(
                handle = handle,
                sizes = entries.map { it.file.sizeBytes }.toLongArray(),
                candidates = nativeCandidates,
                descriptorProvider = RustNativeDescriptorProvider { index ->
                    if (index !in entries.indices) {
                        -1
                    } else {
                        val uri = entries[index].file.uri
                        if (nativeDescriptorProviderOverride != null) {
                            nativeDescriptorProviderOverride(index, uri)
                        } else try {
                            val descriptor = context.contentResolver.openFileDescriptor(uri, "r")
                            if (descriptor == null) {
                                android.util.Log.w(
                                    "RustNativeBridge",
                                    "Descriptor provider returned null: index=$index, uri=$uri"
                                )
                                -1
                            } else {
                                android.util.Log.d(
                                    "RustNativeBridge",
                                    "Detached descriptor opened: index=$index, " +
                                        "sizeBytes=${entries[index].file.sizeBytes}, uri=$uri"
                                )
                                descriptor.use { it.detachFd() }
                            }
                        } catch (error: Throwable) {
                            android.util.Log.e(
                                "RustNativeBridge",
                                "Descriptor provider failed: index=$index, uri=$uri",
                                error
                            )
                            -1
                        }
                    }
                }
            ) ?: run {
                if (coroutineJob?.isActive == false) {
                    android.util.Log.i(
                        "RustNativeBridge",
                        "Native verification stopped after coroutine cancellation: handle=$handle"
                    )
                }
                return@withContext null
            }

            val acceptedGroups = acceptedNativeDuplicateGroups(result)
            if (acceptedGroups == null) {
                android.util.Log.w(
                    "RustNativeBridge",
                    "Native content verification incomplete; retaining Kotlin result. " +
                        "status=" + result.status + ", failures=" + result.failureCount
                )
                return@withContext null
            }
            acceptedGroups
        } catch (cancelled: CancellationException) {
            throw cancelled
        } catch (error: Throwable) {
            android.util.Log.e(
                "RustNativeBridge",
                "Native content verification failed; retaining Kotlin result",
                error
            )
            null
        } finally {
            // Dispose before destroying the handle so a late cancellation
            // cannot target a session that has already been removed.
            cancellationHandle?.dispose()
            try {
                RustNativeBridge.destroySession(handle)
            } catch (_: Throwable) {
                // A failed diagnostic session must not affect Kotlin results.
            }
        }
    }

    /**
     * Compares complete native verified-group metadata against Kotlin's
     * publication order, including member order, group order, size, and wasted
     * bytes. A true result permits the validated native groups to be consumed.
     */
    private fun logNativeContentParity(
        entries: List<Entry>,
        kotlinGroups: List<List<Entry>>,
        nativeGroups: List<RustNativeVerifiedGroup>
    ): Boolean {
        // exactGroup() exposes BigFile instances, not Entry instances.
        // Match them back to the original MediaStore snapshot by URI.
        val indexByUri = entries.mapIndexed { index, entry ->
            entry.file.uri.toString() to index
        }.toMap()

        data class GroupSignature(
            val sizeBytes: Long,
            val wastedBytes: Long,
            val orderedIndices: List<Int>
        ) {
            fun describe(): String =
                "$sizeBytes:$wastedBytes:${orderedIndices.joinToString(",")}"
        }

        fun wastedBytes(sizeBytes: Long, memberCount: Int): Long {
            val duplicateCount = (memberCount - 1).coerceAtLeast(0).toLong()
            return if (duplicateCount != 0L && sizeBytes > Long.MAX_VALUE / duplicateCount) {
                Long.MAX_VALUE
            } else {
                sizeBytes * duplicateCount
            }
        }

        // exactGroup() is the same ordering function used when constructing
        // the user-visible DuplicateGroup, so compare against that order.
        val expectedGroups = kotlinGroups.map { members ->
            val ordered = exactGroup(members).files
            val indices = ordered.mapNotNull { file ->
                indexByUri[file.uri.toString()]
            }
            GroupSignature(
                sizeBytes = ordered.first().sizeBytes,
                wastedBytes = wastedBytes(ordered.first().sizeBytes, ordered.size),
                orderedIndices = indices
            )
        }.sortedWith(
            compareByDescending<GroupSignature> { it.wastedBytes }
                .thenByDescending { it.sizeBytes }
        )

        val actualGroups = nativeGroups.map { group ->
            GroupSignature(
                sizeBytes = group.sizeBytes,
                wastedBytes = group.wastedBytes,
                orderedIndices = group.fileIndices.toList()
            )
        }

        if (expectedGroups == actualGroups) {
            android.util.Log.i(
                "RustNativeBridge",
                "Real MediaStore full duplicate-scan parity PASSED: groups=" +
                    actualGroups.size + ", metadata=complete, ordering=matched"
            )
            return true
        }

        val expectedSet = expectedGroups.map { it.describe() }.toSet()
        val actualSet = actualGroups.map { it.describe() }.toSet()
        android.util.Log.e(
            "RustNativeBridge",
            "Real MediaStore full duplicate-scan parity FAILED: " +
                "kotlinGroups=" + expectedGroups.size +
                ", rustGroups=" + actualGroups.size +
                ", orderedMatch=" + (expectedGroups == actualGroups) +
                ", kotlinOnly=" + (expectedSet - actualSet).take(5) +
                ", rustOnly=" + (actualSet - expectedSet).take(5) +
                ", kotlinFirst=" + expectedGroups.take(3).map { it.describe() } +
                ", rustFirst=" + actualGroups.take(3).map { it.describe() }
        )
        return false
    }

    /**
     * Content verification for same-size/same-name candidate groups.
     *   - ≤ 128 KB: full SHA-256 = exact.
     *   - > 128 KB: head+tail 64 KB fingerprint first; survivors get full SHA-256.
     * Files that fail verification (unreadable / mismatched content) are dropped.
     */
    private suspend fun verifyContent(
        context: Context,
        candidateGroups: List<List<Entry>>
    ): VerificationOutcome {
        if (candidateGroups.isEmpty()) return VerificationOutcome(emptyList(), 0L)

        val all = candidateGroups.flatten().distinctBy { it.canonicalKey }
        val fingerprints = HashMap<String, FingerprintOutcome>()
        var failedItems = 0L

        withContext(Dispatchers.IO) {
            all.chunked(maxParallel).forEach { chunk ->
                coroutineScope {
                    chunk.map { entry ->
                        async { entry.canonicalKey to fingerprint(context, entry) }
                    }.awaitAll().forEach { (key, outcome) ->
                        fingerprints[key] = outcome
                        if (outcome.failed) failedItems++
                    }
                }
            }
        }

        val out = mutableListOf<List<Entry>>()
        for (group in candidateGroups) {
            val byFp = LinkedHashMap<String, MutableList<Entry>>()
            for (entry in group) {
                val fp = fingerprints[entry.canonicalKey]?.value ?: continue
                byFp.getOrPut(fp) { mutableListOf() }.add(entry)
            }

            for (members in byFp.values) {
                if (members.size < 2) continue
                val size = members.first().file.sizeBytes
                if (size <= FINGERPRINT_BYTES.toLong() * 2) {
                    out += members
                } else {
                    val byFull = LinkedHashMap<String, MutableList<Entry>>()
                    withContext(Dispatchers.IO) {
                        members.chunked(maxParallel).forEach { chunk ->
                            coroutineScope {
                                val pairs = chunk.map { entry ->
                                    async {
                                        val full = fullHash(context, entry)
                                        if (full == null) null else entry to full
                                    }
                                }.awaitAll()
                                for (pair in pairs) {
                                    if (pair == null) {
                                        failedItems++
                                    } else {
                                        val (entry, full) = pair
                                        byFull.getOrPut(full) { mutableListOf() }.add(entry)
                                    }
                                }
                            }
                        }
                    }
                    for (verified in byFull.values) if (verified.size >= 2) out += verified
                }
            }
        }
        return VerificationOutcome(out, failedItems)
    }

    private fun fingerprint(context: Context, entry: Entry): FingerprintOutcome {
        val size = entry.file.sizeBytes
        if (size < MIN_DUPLICATE_SIZE) return FingerprintOutcome(null, false)

        val fsPath = entry.file.path.takeIf { it.startsWith("/") }
        if (fsPath != null) {
            val file = File(fsPath)
            if (file.isFile && file.canRead() && file.length() == size) {
                fpFile(file, size)?.let { return FingerprintOutcome(it, false) }
            }
        }
        val uriFingerprint = fpUri(context, entry.file.uri, size)
        return FingerprintOutcome(uriFingerprint, uriFingerprint == null)
    }

    private fun fpFile(file: File, size: Long): String? = try {
        val md = MessageDigest.getInstance("SHA-256")
        val complete = FileInputStream(file).use { input -> readFingerprint(input, md, size) }
        if (complete) {
            val hex = md.digest().joinToString("") { "%02x".format(it.toInt() and 0xff) }
            if (hex == EMPTY_SHA256) null else hex
        } else null
    } catch (_: Exception) { null }

    private fun fpUri(context: Context, uri: Uri, size: Long): String? = try {
        context.contentResolver.openFileDescriptor(uri, "r")?.use { pfd ->
            val md = MessageDigest.getInstance("SHA-256")
            val complete = FileInputStream(pfd.fileDescriptor).use { fis ->
                readFingerprint(fis, md, size)
            }
            if (complete) {
                val hex = md.digest().joinToString("") { "%02x".format(it.toInt() and 0xff) }
                if (hex == EMPTY_SHA256) null else hex
            } else null
        }
    } catch (_: Exception) { null }

    private fun readFingerprint(input: InputStream, md: MessageDigest, size: Long): Boolean {
        if (size <= FINGERPRINT_BYTES.toLong() * 2) {
            val buf = ByteArray(IO_BUFFER)
            var total = 0L
            while (true) {
                val n = input.read(buf)
                if (n < 0) break
                if (n > 0) { md.update(buf, 0, n); total += n }
            }
            return total == size
        }

        val head = ByteArray(FINGERPRINT_BYTES)
        var headRead = 0
        while (headRead < FINGERPRINT_BYTES) {
            val n = input.read(head, headRead, FINGERPRINT_BYTES - headRead)
            if (n < 0) return false
            headRead += n
        }
        md.update(head, 0, headRead)
        md.update(0x01)

        val tailPos = size - FINGERPRINT_BYTES
        if (!skipTo(input, tailPos - headRead)) return false

        val tail = ByteArray(FINGERPRINT_BYTES)
        var tailRead = 0
        while (tailRead < FINGERPRINT_BYTES) {
            val n = input.read(tail, tailRead, FINGERPRINT_BYTES - tailRead)
            if (n < 0) return false
            tailRead += n
        }
        md.update(tail, 0, tailRead)
        return true
    }

    private fun fullHash(context: Context, e: Entry): String? {
        val size = e.file.sizeBytes
        val fsPath = e.file.path.takeIf { it.startsWith("/") }
        if (fsPath != null) {
            val f = File(fsPath)
            if (f.isFile && f.canRead() && f.length() == size) {
                hashFile(f, size)?.let { return it }
            }
        }
        return try {
            context.contentResolver.openFileDescriptor(e.file.uri, "r")?.use { pfd ->
                val md = MessageDigest.getInstance("SHA-256")
                var total = 0L
                FileInputStream(pfd.fileDescriptor).use { fis ->
                    val buf = ByteArray(IO_BUFFER)
                    while (true) {
                        val n = fis.read(buf)
                        if (n < 0) break
                        if (n > 0) { md.update(buf, 0, n); total += n }
                    }
                }
                if (total != size) return null
                val hex = md.digest().joinToString("") { "%02x".format(it.toInt() and 0xff) }
                if (hex == EMPTY_SHA256) null else hex
            }
        } catch (_: Exception) { null }
    }

    private fun hashFile(file: File, size: Long): String? = try {
        val md = MessageDigest.getInstance("SHA-256")
        var total = 0L
        FileInputStream(file).use { input ->
            val buf = ByteArray(IO_BUFFER)
            while (true) {
                val n = input.read(buf)
                if (n < 0) break
                if (n > 0) { md.update(buf, 0, n); total += n }
            }
        }
        if (total != size) null else {
            val hex = md.digest().joinToString("") { "%02x".format(it.toInt() and 0xff) }
            if (hex == EMPTY_SHA256) null else hex
        }
    } catch (_: Exception) { null }

    private fun skipTo(input: InputStream, bytes: Long): Boolean {
        var remaining = bytes
        while (remaining > 0L) {
            val skipped = input.skip(remaining)
            if (skipped > 0L) remaining -= skipped
            else {
                if (input.read() == -1) return false
                remaining -= 1L
            }
        }
        return true
    }

    private fun exactGroup(members: List<Entry>): DuplicateGroup {
        val ordered = members.sortedWith(
            compareBy<Entry>(
                { if (it.hasMarker) 1 else 0 },
                { it.rank },
                { it.file.modifiedTime },
                { it.lowerName.length },
                { it.lowerName },
                { it.file.location }
            )
        ).map { it.file }
        return DuplicateGroup(
            hash = "fp:${members.first().strongKey}",
            sizeBytes = ordered.first().sizeBytes,
            files = ordered
        )
    }

    private fun splitName(name: String): Pair<String, String> {
        val lower = name.lowercase()
        val dot = lower.lastIndexOf('.')
        return if (dot <= 0 || dot == lower.length - 1) lower to ""
        else lower.substring(0, dot) to lower.substring(dot + 1)
    }

    private fun stripStrong(stem: String): String {
        var s = stem
        for (i in 0 until 4) {
            val before = s
            s = PREFIX_COPY.replaceFirst(s, "")
            s = SUFFIX_NUM.replaceFirst(s, "")
            s = SUFFIX_COPY.replaceFirst(s, "")
            s = s.trim().trimEnd('.', '_', '-', ' ')
            if (s == before) break
        }
        return if (s.isBlank()) stem else s
    }

    private fun stripWeak(base: String): String {
        val s = SUFFIX_WEAK.replaceFirst(base, "").trimEnd('.', '_', '-', ' ')
        return if (s.isBlank()) base else s
    }

    private fun getVolumes(context: Context): VolumeEnumeration =
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
            try {
                VolumeEnumeration(MediaStore.getExternalVolumeNames(context).toList())
            } catch (_: SecurityException) {
                VolumeEnumeration(listOf(EXTERNAL_PRIMARY), 1L, permissionDenied = true)
            } catch (_: Exception) {
                VolumeEnumeration(listOf(EXTERNAL_PRIMARY), 1L)
            }
        } else VolumeEnumeration(listOf("external"))

    @Suppress("DEPRECATION")
    private fun queryVolume(
        context: Context,
        collection: Uri,
        volume: String,
        scope: DuplicateScope,
        minSize: Long,
        out: MutableList<Entry>,
        onStart: (Int) -> Unit,
        onRow: () -> Unit
    ): QueryOutcome {
        val projection = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
            arrayOf(
                MediaStore.MediaColumns._ID,
                MediaStore.MediaColumns.DISPLAY_NAME,
                MediaStore.MediaColumns.SIZE,
                MediaStore.MediaColumns.RELATIVE_PATH,
                MediaStore.MediaColumns.DATE_MODIFIED,
                MediaStore.MediaColumns.MIME_TYPE,
                MediaStore.Files.FileColumns.MEDIA_TYPE
            )
        } else {
            arrayOf(
                MediaStore.MediaColumns._ID,
                MediaStore.MediaColumns.DISPLAY_NAME,
                MediaStore.MediaColumns.SIZE,
                MediaStore.MediaColumns.DATA,
                MediaStore.MediaColumns.DATE_MODIFIED,
                MediaStore.MediaColumns.MIME_TYPE,
                MediaStore.Files.FileColumns.MEDIA_TYPE
            )
        }

        val sqlSize = MediaStore.MediaColumns.SIZE
        val sqlType = MediaStore.Files.FileColumns.MEDIA_TYPE
        val selection = "($sqlSize >= ?) OR " +
                "(($sqlSize IS NULL OR $sqlSize = 0) AND $sqlType IN (" +
                "${MediaStore.Files.FileColumns.MEDIA_TYPE_IMAGE}, " +
                "${MediaStore.Files.FileColumns.MEDIA_TYPE_AUDIO}, " +
                "${MediaStore.Files.FileColumns.MEDIA_TYPE_VIDEO}))"
        val args = arrayOf(minSize.toString())

        var failedItems = 0L
        var permissionDenied = false
        var successful = false
        try {
            val cursor = context.contentResolver.query(collection, projection, selection, args, null)
                ?: return QueryOutcome(false, 1L)
            cursor.use { c ->
                val idIdx = c.getColumnIndex(MediaStore.MediaColumns._ID)
                val nameIdx = c.getColumnIndex(MediaStore.MediaColumns.DISPLAY_NAME)
                val sizeIdx = c.getColumnIndex(MediaStore.MediaColumns.SIZE)
                val dateIdx = c.getColumnIndex(MediaStore.MediaColumns.DATE_MODIFIED)
                val mimeIdx = c.getColumnIndex(MediaStore.MediaColumns.MIME_TYPE)
                val typeIdx = c.getColumnIndex(MediaStore.Files.FileColumns.MEDIA_TYPE)
                val locIdx = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q)
                    c.getColumnIndex(MediaStore.MediaColumns.RELATIVE_PATH)
                else c.getColumnIndex(MediaStore.MediaColumns.DATA)
                if (idIdx < 0 || nameIdx < 0 || sizeIdx < 0) return QueryOutcome(false, 1L)

                onStart(c.count)
                successful = true
                while (true) {
                    val hasNext: Boolean
                    try {
                        hasNext = c.moveToNext()
                    } catch (_: SecurityException) {
                        failedItems++
                        permissionDenied = true
                        break
                    } catch (_: Exception) {
                        failedItems++
                        break
                    }
                    if (!hasNext) break
                    onRow()
                    try {
                        val name = if (c.isNull(nameIdx)) "" else c.getString(nameIdx).orEmpty()
                        if (name.isBlank() || name.startsWith('.')) continue

                        val mime = if (mimeIdx >= 0 && !c.isNull(mimeIdx)) c.getString(mimeIdx) else null
                        val mediaType = if (typeIdx >= 0 && !c.isNull(typeIdx)) c.getInt(typeIdx)
                        else MediaStore.Files.FileColumns.MEDIA_TYPE_NONE
                        val isImage = mediaType == MediaStore.Files.FileColumns.MEDIA_TYPE_IMAGE
                        val isVideo = mediaType == MediaStore.Files.FileColumns.MEDIA_TYPE_VIDEO
                        val isAudio = mediaType == MediaStore.Files.FileColumns.MEDIA_TYPE_AUDIO
                        if (isImage && !scope.includeImages) continue
                        if (isVideo && !scope.includeVideos) continue
                        if (isAudio && !scope.includeAudio) continue

                        val isMediaType = isImage || isVideo || isAudio
                        if (!isMediaType && !name.contains('.')) continue

                        val reported = if (c.isNull(sizeIdx)) 0L else c.getLong(sizeIdx)
                        if (reported <= 0L && !isMediaType) continue
                        if (reported in 1 until minSize) continue

                        val rawLoc = if (locIdx >= 0 && !c.isNull(locIdx)) c.getString(locIdx).orEmpty() else ""
                        if (isHiddenPath(rawLoc)) continue
                        if (!scope.includeDownloads && isDownloadPath(rawLoc)) continue

                        val location = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q)
                            "$volume/$rawLoc".trimEnd('/')
                        else rawLoc.substringBeforeLast('/', "")
                        if (isSystemPath(location)) continue

                        val id = c.getLong(idIdx)
                        val uri = Uri.withAppendedPath(collection, id.toString())
                        val fsPath = resolveFsPath(volume, rawLoc, name)

                        // Some MediaStore providers expose directory rows with a
                        // non-directory MIME type. Reject them using the resolved
                        // filesystem metadata as a second, independent check.
                        // isDirectory() is only used for absolute paths; when
                        // scoped-storage metadata is unavailable it returns false
                        // and normal URI-based verification remains unchanged.
                        if (mime.equals(DIRECTORY_MIME, ignoreCase = true) ||
                            (fsPath != null && fsPath.startsWith("/") && File(fsPath).isDirectory)
                        ) {
                            if (BuildConfig.RUST_ANDROID_ENABLED) {
                                android.util.Log.d(
                                    "RustNativeBridge",
                                    "Skipping MediaStore directory entry: id=$id, " +
                                        "name=$name, mime=$mime, mediaType=$mediaType, path=$fsPath"
                                )
                            }
                            continue
                        }

                        val modifiedSec = if (dateIdx >= 0 && !c.isNull(dateIdx)) c.getLong(dateIdx) else 0L
                        val modified = if (modifiedSec > 0L) modifiedSec * 1000L else 0L

                        val (stem, ext) = splitName(name)
                        val baseStrong = stripStrong(stem)
                        val baseWeak = stripWeak(baseStrong)

                        val canonicalKey = fsPath?.lowercase()
                            ?: "$volume|${location.lowercase()}|${name.lowercase()}"

                        out += Entry(
                            file = BigFile(
                                uri = uri,
                                name = name,
                                path = fsPath ?: if (Build.VERSION.SDK_INT < Build.VERSION_CODES.Q) rawLoc else uri.toString(),
                                sizeBytes = reported,
                                isMedia = isImage || isVideo,
                                location = location,
                                modifiedTime = modified
                            ),
                            canonicalKey = canonicalKey,
                            lowerName = name.lowercase(),
                            stem = stem,
                            ext = ext,
                            baseStrong = baseStrong,
                            baseWeak = baseWeak,
                            rank = locationRank(location)
                        )
                    } catch (_: SecurityException) {
                        failedItems++
                        permissionDenied = true
                    } catch (_: Exception) {
                        failedItems++
                    }
                }
            }
            return QueryOutcome(successful, failedItems, permissionDenied)
        } catch (_: SecurityException) {
            return QueryOutcome(successful, failedItems + 1L, permissionDenied = true)
        } catch (_: Exception) {
            return QueryOutcome(successful, failedItems + 1L, permissionDenied)
        }
    }

    private fun resolveZeroSizes(context: Context, entries: List<Entry>): Long {
        val zero = entries.filter { it.file.sizeBytes == 0L }
        if (zero.isEmpty()) return 0L

        val nameCounts = HashMap<String, Int>()
        for (entry in entries) {
            val key = "${entry.baseStrong}|${entry.ext}"
            nameCounts[key] = (nameCounts[key] ?: 0) + 1
        }

        var budget = MAX_SIZE_RESOLVES
        var failedItems = 0L
        for (entry in zero) {
            val key = "${entry.baseStrong}|${entry.ext}"
            if ((nameCounts[key] ?: 0) < 2) continue
            if (budget <= 0) {
                failedItems++
                continue
            }
            budget--
            val real = try {
                context.contentResolver.openAssetFileDescriptor(entry.file.uri, "r")?.use { fd ->
                    fd.length.takeIf { it > 0L }
                }
            } catch (_: Exception) {
                null
            }
            if (real != null) entry.file = entry.file.copy(sizeBytes = real) else failedItems++
        }
        return failedItems
    }

    private fun resolveFsPath(volume: String, relativePath: String, name: String): String? {
        if (name.isBlank()) return null
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.Q) {
            return relativePath.takeIf { it.isNotBlank() }
        }
        val base = if (volume == EXTERNAL_PRIMARY || volume == "external") {
            Environment.getExternalStorageDirectory().absolutePath
        } else "/storage/$volume"
        val rel = relativePath.trimStart('/')
        return if (rel.isEmpty()) "$base/$name" else "$base/$rel$name"
    }

    private fun isDownloadPath(path: String): Boolean {
        val n = path.replace('\\', '/').trimEnd('/').lowercase()
        return n == "download" || n.startsWith("download/") || n.contains("/download/")
    }

    private fun isHiddenPath(path: String): Boolean =
        path.replace('\\', '/').split('/').any { it.length > 1 && it.startsWith('.') }

    private fun isSystemPath(location: String): Boolean {
        val p = "/" + location.lowercase().replace('\\', '/').trim('/') + "/"
        return p.contains("/samsung/music/") ||
                p.contains("/ringtones/") ||
                p.contains("/notifications/") ||
                p.contains("/alarms/") ||
                p.contains("/system/") ||
                p.contains("/android/data/") ||
                p.contains("/android/obb/") ||
                p.contains("/android/media/") ||
                p.contains("/games/") ||
                p.contains("/data files/") ||
                p.contains("/preload") ||
                p.contains("/oem/")
    }

    private fun locationRank(location: String): Int {
        val p = "/" + location.lowercase().replace('\\', '/').trim('/') + "/"
        return when {
            p.contains("/dcim/camera/") -> 0
            p.contains("/whatsapp") || p.contains("/telegram") || p.contains("/signal") -> 9
            p.contains("/dcim/") -> 1
            p.contains("/pictures/") -> 2
            p.contains("/movies/") -> 3
            p.contains("/music/") -> 4
            p.contains("/download/") || p.contains("/downloads/") -> 8
            else -> 5
        }
    }
}