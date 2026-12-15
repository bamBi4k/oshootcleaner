package io.github.bambi4k.oshootcleaner

import android.content.Context
import android.net.Uri
import android.os.Build
import android.os.Environment
import android.provider.MediaStore
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.async
import kotlinx.coroutines.awaitAll
import kotlinx.coroutines.coroutineScope
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withContext
import java.io.File
import java.io.FileInputStream
import java.io.InputStream
import java.security.MessageDigest

/**
 * Finds true byte-for-byte duplicate files indexed by MediaStore.
 *
 * Guarantees:
 *  - File size is ONLY a lossless pre-filter. Only files sharing their verified
 *    byte size with at least one other candidate are hashed.
 *  - Groups are formed strictly by identical full-file SHA-256 digest AND
 *    identical verified byte count.
 *  - Skips directory rows returned by MediaStore.Files.
 *  - Skips unreadable files, short reads, and files smaller than 64 bytes.
 *  - Smart asset-folder rule prevents grouping different-named game/app asset
 *    files that happen to share identical bytes.
 *  - Bounded parallel hashing for speed.
 */
object DuplicateFinder {

    private const val BUFFER_SIZE = 256 * 1024
    private const val EXTERNAL_PRIMARY = "external_primary"
    private const val MIN_HASH_SIZE = 64L
    private const val EMPTY_SHA256 =
        "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"

    // Must be a regular val (not const): Runtime.getRuntime() is evaluated at runtime.
    private val maxParallel: Int
        get() = maxOf(2, Runtime.getRuntime().availableProcessors())

    private data class Candidate(
        val file: BigFile,
        val canonicalKey: String,
        val fsPath: String?
    )

    private data class HashedCandidate(
        val candidate: Candidate,
        val digest: String,
        val actualBytes: Long
    )

    fun findDuplicates(
        context: Context,
        scope: DuplicateScope = DuplicateScope.DEFAULT,
        onProgress: (scanned: Int, total: Int) -> Unit = { _, _ -> }
    ): List<DuplicateGroup> {
        if (!scope.includeInternal && !scope.includeSdCard) {
            onProgress(0, 0)
            return emptyList()
        }

        val candidates = mutableListOf<Candidate>()

        for (volume in getVolumes(context)) {
            val isPrimary = volume == EXTERNAL_PRIMARY || volume == "external"
            if ((isPrimary && !scope.includeInternal) || (!isPrimary && !scope.includeSdCard)) {
                continue
            }
            val collection = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
                MediaStore.Files.getContentUri(volume)
            } else {
                MediaStore.Files.getContentUri("external")
            }
            candidates += queryVolume(context, collection, volume, scope)
        }

        val effectiveMinSize = maxOf(scope.minSizeBytes, MIN_HASH_SIZE)
        val unique = candidates
            .filter { it.file.sizeBytes >= effectiveMinSize }
            .distinctBy { it.canonicalKey }

        onProgress(0, unique.size)
        if (unique.size < 2) return emptyList()

        // Lossless size pre-filter: files with a unique verified size cannot be
        // byte-identical duplicates. Only size-collision groups are hashed.
        val sizeBuckets = unique
            .groupBy { it.file.sizeBytes }
            .filter { (_, list) -> list.size >= 2 }

        val toHash = sizeBuckets.values.flatten()
        val skipped = unique.size - toHash.size
        if (skipped > 0) onProgress(skipped, unique.size)

        if (toHash.size < 2) {
            onProgress(unique.size, unique.size)
            return emptyList()
        }

        val hashedList = mutableListOf<HashedCandidate>()
        var completed = skipped

        runBlocking {
            withContext(Dispatchers.IO) {
                toHash.chunked(maxParallel).forEach { chunk ->
                    coroutineScope {
                        val results = chunk.map { cand ->
                            async {
                                val res = hashCandidate(context, cand)
                                completed++
                                onProgress(completed, unique.size)
                                cand to res
                            }
                        }.awaitAll()

                        for ((cand, res) in results) {
                            if (res == null) continue
                            val (digest, bytes) = res
                            if (digest == EMPTY_SHA256 || bytes < effectiveMinSize) continue
                            hashedList += HashedCandidate(cand, digest, bytes)
                        }
                    }
                }
            }
        }

        val byDigest = LinkedHashMap<String, MutableList<HashedCandidate>>()
        for (h in hashedList) {
            byDigest.getOrPut(h.digest) { mutableListOf() }.add(h)
        }

        val groups = mutableListOf<DuplicateGroup>()

        for ((digest, matching) in byDigest) {
            if (matching.size < 2) continue

            val distinct = matching.distinctBy { it.candidate.canonicalKey }
            if (distinct.size < 2) continue

            val filtered = filterSmartDuplicates(distinct)
            if (filtered.size < 2) continue

            val byteCounts = filtered.map { it.actualBytes }.distinct()
            if (byteCounts.size != 1) continue

            val realSize = byteCounts.first()
            if (realSize < effectiveMinSize) continue

            val ordered = filtered
                .sortedWith(
                    compareBy<HashedCandidate>(
                        { locationRank(it.candidate.file.location) },
                        { it.candidate.file.name.lowercase() },
                        { it.candidate.file.location.lowercase() }
                    )
                )
                .map { hc -> hc.candidate.file.copy(sizeBytes = hc.actualBytes) }

            groups += DuplicateGroup(
                hash = "sha256:$digest",
                sizeBytes = realSize,
                files = ordered
            )
        }

        return groups.sortedWith(
            compareByDescending<DuplicateGroup> { it.wastedBytes }
                .thenByDescending { it.sizeBytes }
        )
    }

    /**
     * Smart duplicate filter applied to candidates sharing the same SHA-256:
     *
     * 1. Files in the SAME parent directory with DIFFERENT filenames are never
     *    grouped together (e.g. Morrowind Sound/Fx/Alteration Hit.wav vs
     *    Conjuration Hit.wav — different asset slots that happen to share bytes).
     * 2. Inside game/app asset trees (/Games/, /Android/data/, /Android/obb/),
     *    files with DIFFERENT filenames are not grouped even across directories.
     * 3. Everywhere else (user data: Download, Pictures, DCIM, WhatsApp, ...),
     *    byte-identical files are grouped even if filenames differ.
     */
    private fun filterSmartDuplicates(list: List<HashedCandidate>): List<HashedCandidate> {
        val result = mutableListOf<HashedCandidate>()
        val groupedByDir = list.groupBy { parentDir(it) }

        for ((dir, inDir) in groupedByDir) {
            if (inDir.size == 1) {
                result += inDir
                continue
            }
            val byName = inDir.groupBy { it.candidate.file.name.lowercase() }
            for ((_, sameName) in byName) {
                if (sameName.size >= 2) {
                    result += sameName
                } else {
                    val name = sameName.first().candidate.file.name.lowercase()
                    val crossDirMatch = list.any {
                        parentDir(it) != dir && it.candidate.file.name.lowercase() == name
                    }
                    if (crossDirMatch) result += sameName.first()
                }
            }
        }

        val finalList = result.filter { hc ->
            if (!isAssetPath(hc.candidate.file.location)) return@filter true
            val name = hc.candidate.file.name.lowercase()
            result.count { it.candidate.file.name.lowercase() == name } >= 2
        }

        return finalList.distinctBy { it.candidate.canonicalKey }
    }

    private fun parentDir(hc: HashedCandidate): String {
        val path = hc.candidate.fsPath ?: hc.candidate.file.location
        return path.substringBeforeLast('/', "").lowercase()
    }

    private fun isAssetPath(location: String): Boolean {
        val p = location.lowercase()
        return p.contains("/games/") ||
                p.contains("/android/data/") ||
                p.contains("/android/obb/") ||
                p.contains("/data files/")
    }

    private fun getVolumes(context: Context): List<String> {
        return if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
            try {
                MediaStore.getExternalVolumeNames(context).toList()
            } catch (_: Throwable) {
                listOf(EXTERNAL_PRIMARY)
            }
        } else {
            listOf("external")
        }
    }

    @Suppress("DEPRECATION")
    private fun queryVolume(
        context: Context,
        collection: Uri,
        volume: String,
        scope: DuplicateScope
    ): List<Candidate> {
        val resolver = context.contentResolver
        val result = mutableListOf<Candidate>()

        val projection = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
            arrayOf(
                MediaStore.MediaColumns._ID,
                MediaStore.MediaColumns.DISPLAY_NAME,
                MediaStore.MediaColumns.SIZE,
                MediaStore.MediaColumns.RELATIVE_PATH,
                MediaStore.MediaColumns.DATE_MODIFIED,
                MediaStore.Files.FileColumns.MEDIA_TYPE
            )
        } else {
            arrayOf(
                MediaStore.MediaColumns._ID,
                MediaStore.MediaColumns.DISPLAY_NAME,
                MediaStore.MediaColumns.SIZE,
                MediaStore.MediaColumns.DATA,
                MediaStore.MediaColumns.DATE_MODIFIED,
                MediaStore.Files.FileColumns.MEDIA_TYPE
            )
        }

        try {
            resolver.query(collection, projection, null, null, null)?.use { cursor ->
                val idCol = cursor.getColumnIndex(MediaStore.MediaColumns._ID)
                val nameCol = cursor.getColumnIndex(MediaStore.MediaColumns.DISPLAY_NAME)
                val sizeCol = cursor.getColumnIndex(MediaStore.MediaColumns.SIZE)
                val dateCol = cursor.getColumnIndex(MediaStore.MediaColumns.DATE_MODIFIED)
                val typeCol = cursor.getColumnIndex(MediaStore.Files.FileColumns.MEDIA_TYPE)
                val locCol = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
                    cursor.getColumnIndex(MediaStore.MediaColumns.RELATIVE_PATH)
                } else {
                    cursor.getColumnIndex(MediaStore.MediaColumns.DATA)
                }

                if (idCol < 0 || sizeCol < 0) return result

                while (cursor.moveToNext()) {
                    val reportedSize = cursor.getLong(sizeCol)
                    if (reportedSize <= 0L) continue

                    val mediaType = if (typeCol >= 0 && !cursor.isNull(typeCol)) {
                        cursor.getInt(typeCol)
                    } else MediaStore.Files.FileColumns.MEDIA_TYPE_NONE

                    val isImage = mediaType == MediaStore.Files.FileColumns.MEDIA_TYPE_IMAGE
                    val isVideo = mediaType == MediaStore.Files.FileColumns.MEDIA_TYPE_VIDEO
                    val isAudio = mediaType == MediaStore.Files.FileColumns.MEDIA_TYPE_AUDIO

                    if (isImage && !scope.includeImages) continue
                    if (isVideo && !scope.includeVideos) continue
                    if (isAudio && !scope.includeAudio) continue

                    val name = if (nameCol >= 0 && !cursor.isNull(nameCol)) {
                        cursor.getString(nameCol).orEmpty()
                    } else ""
                    val rawLoc = if (locCol >= 0 && !cursor.isNull(locCol)) {
                        cursor.getString(locCol).orEmpty()
                    } else ""

                    if (name.isBlank()) continue
                    if (!scope.includeDownloads && isDownloadPath(rawLoc)) continue

                    val fsPath = resolveFsPath(volume, rawLoc, name)
                    val actualSize: Long
                    if (fsPath != null) {
                        val f = File(fsPath)
                        if (f.isDirectory) continue
                        if (!f.isFile) continue
                        val hasExtension = name.contains('.')
                        if (!hasExtension && !isImage && !isVideo && !isAudio) continue
                        if (!f.canRead()) continue
                        val len = f.length()
                        if (len < scope.minSizeBytes) continue
                        actualSize = len
                    } else {
                        val hasExtension = name.contains('.')
                        if (mediaType == MediaStore.Files.FileColumns.MEDIA_TYPE_NONE && !hasExtension) continue
                        if (reportedSize < scope.minSizeBytes) continue
                        actualSize = reportedSize
                    }

                    val location = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
                        "$volume/$rawLoc".trimEnd('/')
                    } else {
                        rawLoc.substringBeforeLast('/', "")
                    }

                    val id = cursor.getLong(idCol)
                    val uri = Uri.withAppendedPath(collection, id.toString())
                    val modified = if (dateCol >= 0 && !cursor.isNull(dateCol)) {
                        cursor.getLong(dateCol)
                    } else 0L

                    val canonicalKey = fsPath?.lowercase()
                        ?: buildString {
                            append(volume).append('|')
                            append(location.lowercase()).append('|')
                            append(name.lowercase())
                        }

                    result += Candidate(
                        file = BigFile(
                            uri = uri,
                            name = name,
                            path = fsPath ?: if (Build.VERSION.SDK_INT < Build.VERSION_CODES.Q) {
                                rawLoc
                            } else uri.toString(),
                            sizeBytes = actualSize,
                            isMedia = isImage || isVideo,
                            location = location,
                            modifiedTime = modified
                        ),
                        canonicalKey = canonicalKey,
                        fsPath = fsPath
                    )
                }
            }
        } catch (_: SecurityException) {
        } catch (_: Exception) {
        }

        return result
    }

    private fun resolveFsPath(volume: String, relativePath: String, name: String): String? {
        if (name.isBlank()) return null

        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.Q) {
            return relativePath.takeIf { it.isNotBlank() }
        }

        val base: String = if (volume == EXTERNAL_PRIMARY || volume == "external") {
            Environment.getExternalStorageDirectory().absolutePath
        } else {
            "/storage/$volume"
        }

        val rel = relativePath.trimStart('/')
        return if (rel.isEmpty()) "$base/$name" else "$base/$rel$name"
    }

    private fun isDownloadPath(path: String): Boolean {
        val normalized = path.replace('\\', '/').trimEnd('/').lowercase()
        return normalized == "download" ||
                normalized.startsWith("download/") ||
                normalized.contains("/download/")
    }

    private fun hashCandidate(context: Context, cand: Candidate): Pair<String, Long>? {
        cand.fsPath?.let { path ->
            val f = File(path)
            if (!f.isDirectory && f.isFile && f.canRead()) {
                val len = f.length()
                if (len >= MIN_HASH_SIZE) {
                    val digest = hashFileStrict(f)
                    if (digest != null) return digest to len
                }
            }
        }
        return hashContentUriStrict(context, cand.file.uri)
    }

    private fun hashFileStrict(file: File): String? {
        return try {
            val digest = MessageDigest.getInstance("SHA-256")
            var total = 0L
            FileInputStream(file).use { input ->
                val buffer = ByteArray(BUFFER_SIZE)
                while (true) {
                    val n = input.read(buffer)
                    if (n < 0) break
                    if (n > 0) {
                        digest.update(buffer, 0, n)
                        total += n
                    }
                }
            }
            if (total < MIN_HASH_SIZE) return null
            val hex = digest.digest().joinToString("") { "%02x".format(it.toInt() and 0xff) }
            if (hex == EMPTY_SHA256) null else hex
        } catch (_: Exception) {
            null
        }
    }

    private fun hashContentUriStrict(context: Context, uri: Uri): Pair<String, Long>? {
        fun readAll(stream: InputStream?): Pair<MessageDigest, Long>? {
            if (stream == null) return null
            val digest = MessageDigest.getInstance("SHA-256")
            var total = 0L
            stream.use { input ->
                val buffer = ByteArray(BUFFER_SIZE)
                while (true) {
                    val n = input.read(buffer)
                    if (n < 0) break
                    if (n > 0) {
                        digest.update(buffer, 0, n)
                        total += n
                    }
                }
            }
            return if (total > 0L) digest to total else null
        }

        try {
            context.contentResolver.openFileDescriptor(uri, "r")?.use { pfd ->
                val fdStream = FileInputStream(pfd.fileDescriptor)
                val res = readAll(fdStream)
                if (res != null) {
                    val hex = res.first.digest().joinToString("") {
                        "%02x".format(it.toInt() and 0xff)
                    }
                    if (hex != EMPTY_SHA256) return hex to res.second
                }
            }
        } catch (_: Exception) {
        }

        try {
            val res = readAll(context.contentResolver.openInputStream(uri))
            if (res != null) {
                val hex = res.first.digest().joinToString("") {
                    "%02x".format(it.toInt() and 0xff)
                }
                if (hex != EMPTY_SHA256) return hex to res.second
            }
        } catch (_: Exception) {
        }

        return null
    }

    private fun locationRank(location: String): Int {
        val path = location.lowercase()
        return when {
            path.contains("/dcim/camera") -> 0
            path.contains("/dcim/") -> 1
            path.contains("/pictures/") -> 2
            path.contains("/movies/") -> 3
            path.contains("/music/") -> 4
            path.contains("/download/") -> 8
            path.contains("/downloads/") -> 8
            path.contains("/whatsapp") -> 9
            path.contains("/telegram") -> 9
            else -> 5
        }
    }
}