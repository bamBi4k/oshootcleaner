package io.github.bambi4k.oshootcleaner

import android.content.ClipData
import android.content.ClipboardManager
import android.content.Context
import android.content.Intent
import android.net.Uri
import android.os.Build
import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.foundation.ExperimentalFoundationApi
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.combinedClickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.OutlinedTextFieldDefaults
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.produceState
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.semantics.ProgressBarRangeInfo
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.progressBarRangeInfo
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.launch
import kotlinx.coroutines.currentCoroutineContext
import kotlinx.coroutines.ensureActive
import kotlinx.coroutines.job
import kotlinx.coroutines.withContext

private data class AnalysisProjectedLists(
    val bigFiles: List<BigFile>,
    val visibleBigFiles: List<BigFile>,
    val duplicateGroups: List<DuplicateGroup>,
    val visibleDuplicateGroups: List<DuplicateGroup>,
    val duplicateDeletionFiles: List<BigFile>,
    val duplicateGroupCount: Int,
    val duplicateFileCount: Int,
    val duplicateWastedBytes: Long,
    val unusedApps: List<UnusedApp>,
    val visibleUnusedApps: List<UnusedApp>,
    val foreignCaches: List<ForeignCacheInfo>,
    val unusedHistoryInsufficient: Boolean,
    val unusedHistoryDaysAvailable: Int,
)

private enum class AnalysisProjectionSource {
    PENDING,
    RUST,
    KOTLIN,
}

private data class AnalysisProjectionAttempt(
    val source: AnalysisProjectionSource,
    val lists: AnalysisProjectedLists? = null,
    val fallbackReason: String? = null,
)

private fun <T> mapProjectionIndices(indices: IntArray, source: List<T>): List<T>? {
    val mapped = ArrayList<T>(indices.size)
    for (index in indices) {
        if (index !in source.indices) return null
        mapped += source[index]
    }
    return mapped
}

private fun mapAnalysisProjection(
    result: AnalysisResult,
    projection: RustAnalysisListProjection,
): AnalysisProjectedLists? {
    val bigFiles = mapProjectionIndices(projection.bigFileIndices, result.bigFiles)
        ?: return null
    val visibleBigFiles = mapProjectionIndices(
        projection.visibleBigFileIndices, result.bigFiles,
    ) ?: return null
    if (visibleBigFiles != bigFiles.take(30)) return null
    val duplicateGroups = ArrayList<DuplicateGroup>(projection.duplicateGroups.size)
    for (row in projection.duplicateGroups) {
        val group = result.duplicateGroups.getOrNull(row.groupIndex) ?: return null
        val files = mapProjectionIndices(row.fileIndices, group.files) ?: return null
        if (files.size < 2) return null
        duplicateGroups += group.copy(files = files)
    }
    val visibleDuplicateGroups = ArrayList<DuplicateGroup>(
        projection.visibleDuplicateGroups.size,
    )
    for ((visibleIndex, row) in projection.visibleDuplicateGroups.withIndex()) {
        val fullRow = projection.duplicateGroups.getOrNull(visibleIndex) ?: return null
        if (row.groupIndex != fullRow.groupIndex ||
            !row.fileIndices.contentEquals(
                fullRow.fileIndices.take(4).toIntArray(),
            )
        ) return null
        val group = result.duplicateGroups.getOrNull(row.groupIndex) ?: return null
        val files = mapProjectionIndices(row.fileIndices, group.files) ?: return null
        if (files.size < 2) return null
        visibleDuplicateGroups += group.copy(files = files)
    }
    if (visibleDuplicateGroups.size != minOf(10, duplicateGroups.size)) return null

    val duplicateDeletionFiles = ArrayList<BigFile>()
    if (projection.duplicateDeletionGroups.size != duplicateGroups.size) return null
    for ((groupIndex, deletionRow) in projection.duplicateDeletionGroups.withIndex()) {
        val fullRow = projection.duplicateGroups.getOrNull(groupIndex) ?: return null
        if (deletionRow.groupIndex != fullRow.groupIndex ||
            !deletionRow.fileIndices.contentEquals(fullRow.fileIndices.drop(1).toIntArray())
        ) return null
        val sourceGroup = result.duplicateGroups.getOrNull(deletionRow.groupIndex) ?: return null
        val files = mapProjectionIndices(deletionRow.fileIndices, sourceGroup.files) ?: return null
        if (files.isEmpty()) return null
        duplicateDeletionFiles += files
    }

    val duplicateFileCount = duplicateGroups.sumOf { (it.files.size - 1).coerceAtLeast(0) }
    val duplicateWastedBytes = duplicateGroups.fold(0L) { total, group ->
        total + group.sizeBytes * (group.files.size - 1).coerceAtLeast(0).toLong()
    }
    if (projection.duplicateGroupCount != duplicateGroups.size ||
        projection.duplicateFileCount != duplicateFileCount ||
        projection.duplicateWastedBytes != duplicateWastedBytes
    ) return null

    val unusedApps = mapProjectionIndices(projection.unusedAppIndices, result.unusedApps.apps)
        ?: return null
    val visibleUnusedApps = mapProjectionIndices(
        projection.visibleUnusedAppIndices, result.unusedApps.apps,
    ) ?: return null
    val foreignCaches = mapProjectionIndices(projection.foreignCacheIndices, result.foreignCaches)
        ?: return null
    return AnalysisProjectedLists(
        bigFiles,
        visibleBigFiles,
        duplicateGroups,
        visibleDuplicateGroups,
        duplicateDeletionFiles,
        projection.duplicateGroupCount,
        projection.duplicateFileCount,
        projection.duplicateWastedBytes,
        unusedApps,
        visibleUnusedApps,
        foreignCaches,
        projection.unusedHistoryInsufficient,
        projection.unusedHistoryDaysAvailable,
    )
}

@Composable
fun AnalysisTab(theme: ThemeSpec) {
    val context = LocalContext.current
    val scope = rememberCoroutineScope()

    var dupeScope by remember { mutableStateOf(DuplicateScope.load(context)) }
    var isScanning by remember { mutableStateOf(false) }
    var scanJob by remember { mutableStateOf<Job?>(null) }
    var progress by remember { mutableStateOf(0f) }
    var progressLabel by remember { mutableStateOf("") }
    var result by remember {
        mutableStateOf(
            if (AnalysisPrefs.isStale(context)) null
            else AnalysisResultCache.get(dupeScope)
        )
    }
    var pendingDelete by remember { mutableStateOf<PendingDeletion?>(null) }
    var previewFile by remember { mutableStateOf<BigFile?>(null) }

    var searchOpen by remember { mutableStateOf(false) }
    var searchQuery by remember { mutableStateOf("") }

    var sortMode by remember { mutableStateOf(AnalysisPrefs.sort(context)) }
    var sortMenuOpen by remember { mutableStateOf(false) }

    var lastScanMs by remember { mutableStateOf(AnalysisPrefs.lastScanMs(context)) }
    var isStale by remember { mutableStateOf(AnalysisPrefs.isStale(context)) }

    var deleteToast by remember { mutableStateOf<String?>(null) }
    LaunchedEffect(deleteToast) {
        if (deleteToast != null) {
            kotlinx.coroutines.delay(2200)
            deleteToast = null
        }
    }

    var scopePickerOpen by remember { mutableStateOf(false) }

    var selectedUris by remember { mutableStateOf(setOf<Uri>()) }

    OnResumeEffect {
        isStale = AnalysisPrefs.isStale(context)
    }

    fun toggleSelection(uri: Uri) {
        selectedUris = if (selectedUris.contains(uri)) selectedUris - uri else selectedUris + uri
    }

    fun clearSelection() { selectedUris = emptySet() }

    fun selectedFiles(): List<BigFile> {
        val r = result ?: return emptyList()
        val allBig = r.bigFiles
        val allDupes = r.duplicateGroups.flatMap { it.files }
        return (allBig + allDupes).filter { selectedUris.contains(it.uri) }.distinctBy { it.uri }
    }

    fun runScan() {
        val scopeSnapshot = dupeScope
        isScanning = true
        progress = 0f
        clearSelection()
        ScanService.start(context)
        scanJob = scope.launch {
            try {
                val newResult = withContext(Dispatchers.IO) {
                    scanEverything(context, scopeSnapshot) { p, label ->
                        progress = p
                        progressLabel = label
                        ScanService.update(context, p, label)
                    }
                }
                result = newResult
                AnalysisResultCache.put(scopeSnapshot, newResult)
                AnalysisPrefs.setLastScanNow(context)
                lastScanMs = System.currentTimeMillis()
                isStale = false
            } finally {
                isScanning = false
                scanJob = null
                ScanService.stop(context)
            }
        }
    }

    Column(
        modifier = Modifier
            .fillMaxSize()
            .verticalScroll(rememberScrollState())
            .padding(horizontal = 20.dp)
    ) {
        Spacer(Modifier.height(20.dp))

        Row(verticalAlignment = Alignment.CenterVertically) {
            Column(modifier = Modifier.weight(1f)) {
                Text(
                    stringResource(R.string.analysis_title),
                    fontSize = 22.sp,
                    fontWeight = FontWeight.Bold,
                    color = theme.fontsHeadings
                )
                Text(
                    lastScanLabel(lastScanMs),
                    color = theme.fontsSecondary,
                    fontSize = 11.sp
                )
            }
            if (result != null) {
                Row(horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                    TextToggleButton(
                        label = stringResource(R.string.analysis_btn_search),
                        active = searchOpen,
                        theme = theme
                    ) {
                        searchOpen = !searchOpen
                        if (!searchOpen) searchQuery = ""
                    }
                    TextToggleButton(
                        label = stringResource(R.string.analysis_btn_sort),
                        active = sortMenuOpen,
                        theme = theme
                    ) {
                        sortMenuOpen = !sortMenuOpen
                    }
                }
            }
        }

        Spacer(Modifier.height(12.dp))

        AnimatedVisibility(visible = searchOpen, enter = fadeIn(), exit = fadeOut()) {
            OutlinedTextField(
                value = searchQuery,
                onValueChange = { searchQuery = it },
                placeholder = {
                    Text(
                        stringResource(R.string.analysis_search_hint),
                        color = theme.fontsSecondary,
                        fontSize = 13.sp
                    )
                },
                singleLine = true,
                keyboardOptions = KeyboardOptions(imeAction = ImeAction.Search),
                keyboardActions = KeyboardActions(onSearch = { }),
                colors = OutlinedTextFieldDefaults.colors(
                    focusedTextColor = theme.fontsPrimary,
                    unfocusedTextColor = theme.fontsPrimary,
                    focusedBorderColor = theme.buttonPrimaryBg,
                    unfocusedBorderColor = theme.bevelBorder,
                    cursorColor = theme.buttonPrimaryBg,
                    focusedContainerColor = theme.bgSurface,
                    unfocusedContainerColor = theme.bgSurface
                ),
                modifier = Modifier.fillMaxWidth()
            )
            Spacer(Modifier.height(12.dp))
        }

        AnimatedVisibility(visible = sortMenuOpen, enter = fadeIn(), exit = fadeOut()) {
            SortMenu(
                current = sortMode,
                theme = theme,
                onSelect = {
                    sortMode = it
                    AnalysisPrefs.setSort(context, it)
                    sortMenuOpen = false
                }
            )
            Spacer(Modifier.height(12.dp))
        }

        if (isStale && result != null && !isScanning) {
            Row(
                modifier = Modifier
                    .fillMaxWidth()
                    .clip(RoundedCornerShape(12.dp))
                    .background(theme.consoleWarning.copy(alpha = 0.18f))
                    .border(1.dp, theme.consoleWarning.copy(alpha = 0.5f), RoundedCornerShape(12.dp))
                    .padding(horizontal = 14.dp, vertical = 12.dp),
                verticalAlignment = Alignment.CenterVertically
            ) {
                Text(
                    stringResource(R.string.analysis_stale_message),
                    color = theme.fontsPrimary,
                    fontSize = 12.sp,
                    modifier = Modifier.weight(1f)
                )
                TextButton(onClick = { runScan() }) {
                    Text(
                        stringResource(R.string.analysis_stale_action),
                        color = theme.buttonPrimaryBg,
                        fontSize = 12.sp,
                        fontWeight = FontWeight.SemiBold
                    )
                }
            }
            Spacer(Modifier.height(12.dp))
        }

        if (selectedUris.isNotEmpty()) {
            SelectionActionBar(
                count = selectedUris.size,
                theme = theme,
                onDelete = {
                    val files = selectedFiles()
                    if (files.isNotEmpty()) {
                        pendingDelete = PendingDeletion.Multi(files)
                    }
                },
                onCancel = { clearSelection() }
            )
            Spacer(Modifier.height(12.dp))
        }

        if (!isScanning && result == null) {
            Row(
                modifier = Modifier
                    .fillMaxWidth()
                    .clip(RoundedCornerShape(12.dp))
                    .background(theme.bgSurface)
                    .clickable { scopePickerOpen = !scopePickerOpen }
                    .padding(14.dp),
                verticalAlignment = Alignment.CenterVertically
            ) {
                Text(
                    stringResource(R.string.analysis_scope_title),
                    color = theme.fontsPrimary,
                    fontSize = 13.sp,
                    fontWeight = FontWeight.Medium,
                    modifier = Modifier.weight(1f)
                )
                Text(
                    scopeSummary(context, dupeScope),
                    color = theme.fontsSecondary,
                    fontSize = 12.sp,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                    modifier = Modifier.widthIn(max = 132.dp)
                )
            }

            if (scopePickerOpen) {
                Spacer(Modifier.height(8.dp))
                Column(
                    modifier = Modifier
                        .fillMaxWidth()
                        .clip(RoundedCornerShape(12.dp))
                        .background(theme.bgSurface)
                        .padding(8.dp)
                ) {
                    ScopeToggle(
                        stringResource(R.string.analysis_scope_images),
                        dupeScope.includeImages, theme
                    ) { v ->
                        dupeScope = dupeScope.copy(includeImages = v)
                        DuplicateScope.save(context, dupeScope)
                    }
                    ScopeToggle(
                        stringResource(R.string.analysis_scope_videos),
                        dupeScope.includeVideos, theme
                    ) { v ->
                        dupeScope = dupeScope.copy(includeVideos = v)
                        DuplicateScope.save(context, dupeScope)
                    }
                    ScopeToggle(
                        stringResource(R.string.analysis_scope_audio),
                        dupeScope.includeAudio, theme
                    ) { v ->
                        dupeScope = dupeScope.copy(includeAudio = v)
                        DuplicateScope.save(context, dupeScope)
                    }
                    if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
                        ScopeToggle(
                            stringResource(R.string.analysis_scope_downloads),
                            dupeScope.includeDownloads, theme
                        ) { v ->
                            dupeScope = dupeScope.copy(includeDownloads = v)
                            DuplicateScope.save(context, dupeScope)
                        }
                    }
                    ScopeToggle(
                        stringResource(R.string.analysis_scope_internal),
                        dupeScope.includeInternal, theme
                    ) { v ->
                        if (!v && !dupeScope.includeSdCard) return@ScopeToggle
                        dupeScope = dupeScope.copy(includeInternal = v)
                        DuplicateScope.save(context, dupeScope)
                    }
                    ScopeToggle(
                        stringResource(R.string.analysis_scope_sdcard),
                        dupeScope.includeSdCard, theme
                    ) { v ->
                        if (!v && !dupeScope.includeInternal) return@ScopeToggle
                        dupeScope = dupeScope.copy(includeSdCard = v)
                        DuplicateScope.save(context, dupeScope)
                    }
                    MinSizeRow(dupeScope.minSizeBytes, theme) { v ->
                        dupeScope = dupeScope.copy(minSizeBytes = v)
                        DuplicateScope.save(context, dupeScope)
                    }
                }
            }

            Spacer(Modifier.height(12.dp))

            PrimaryButton(
                label = stringResource(R.string.analysis_start),
                theme = theme,
                enabled = !isScanning
            ) { runScan() }
        }

        if (isScanning) {
            Column(
                modifier = Modifier
                    .fillMaxWidth()
                    .clip(RoundedCornerShape(12.dp))
                    .background(theme.bgSurface)
                    .padding(16.dp)
            ) {
                Row(verticalAlignment = Alignment.CenterVertically) {
                    Text(
                        progressLabel,
                        color = theme.fontsSecondary,
                        fontSize = 12.sp,
                        modifier = Modifier.weight(1f),
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis
                    )
                    Text(
                        text = "${(progress.coerceIn(0f, 1f) * 100).toInt()}%",
                        color = theme.fontsPrimary,
                        fontSize = 12.sp,
                        fontWeight = FontWeight.SemiBold
                    )
                    TextButton(
                        onClick = { scanJob?.cancel() },
                        enabled = scanJob?.isActive == true
                    ) {
                        Text(
                            stringResource(R.string.action_cancel),
                            color = theme.consoleError,
                            fontSize = 12.sp
                        )
                    }
                }
                Spacer(Modifier.height(8.dp))
                Box(
                    modifier = Modifier
                        .fillMaxWidth()
                        .height(6.dp)
                        .clip(RoundedCornerShape(3.dp))
                        .background(theme.bgCrust)
                        .semantics {
                            contentDescription = progressLabel
                            progressBarRangeInfo = ProgressBarRangeInfo(
                                progress.coerceIn(0f, 1f),
                                0f..1f
                            )
                        }
                ) {
                    Box(
                        modifier = Modifier
                            .fillMaxHeight()
                            .fillMaxWidth(progress.coerceIn(0f, 1f))
                            .clip(RoundedCornerShape(3.dp))
                            .background(ProgressPalette.primary)
                    )
                }
            }
        }

        result?.let { r ->
            val query = searchQuery
            // Rust owns section availability when validated metadata is attached.
            // Complete and partial sections remain available; unavailable outcomes
            // stay hidden. Missing metadata preserves the Kotlin fallback.
            val sectionAvailable: (Int) -> Boolean = { kind ->
                r.presentation?.sections?.getOrNull(kind)
                    ?.takeIf { it.kind == kind }
                    ?.available ?: true
            }

            // JNI projection runs off the main thread. The captured clock keeps
            // the 60-day cutoff and displayed day counts consistent for this query.
            val projectionNowMs = remember(r) { System.currentTimeMillis() }
            val projectionAttempt by produceState(
                initialValue = AnalysisProjectionAttempt(AnalysisProjectionSource.PENDING),
                r,
                r.nativeSnapshotLease,
                query,
                sortMode,
                projectionNowMs,
            ) {
                value = withContext(Dispatchers.Default) {
                    val lease = r.nativeSnapshotLease
                    if (lease == null) {
                        AnalysisProjectionAttempt(
                            AnalysisProjectionSource.KOTLIN,
                            fallbackReason = "snapshot_lease_unavailable",
                        )
                    } else {
                        val nativeResult = runCatching {
                            lease.projectLists(query, sortMode, projectionNowMs)
                        }
                        val native = nativeResult.getOrNull()
                        if (native == null) {
                            AnalysisProjectionAttempt(
                                AnalysisProjectionSource.KOTLIN,
                                fallbackReason = if (nativeResult.isFailure) {
                                    "native_projection_exception"
                                } else {
                                    "native_projection_unavailable"
                                },
                            )
                        } else {
                            val mapped = mapAnalysisProjection(r, native)
                            if (mapped == null) {
                                AnalysisProjectionAttempt(
                                    AnalysisProjectionSource.KOTLIN,
                                    fallbackReason = "invalid_projection_indices",
                                )
                            } else {
                                AnalysisProjectionAttempt(
                                    AnalysisProjectionSource.RUST,
                                    lists = mapped,
                                )
                            }
                        }
                    }
                }
            }
            val rustLists = projectionAttempt.lists

            // Emit at most one diagnostic for each source per AnalysisResult.
            // Query/sort changes that keep using the same source stay silent.
            val loggedProjectionSources = remember(r) {
                mutableSetOf<AnalysisProjectionSource>()
            }
            LaunchedEffect(r, projectionAttempt.source, projectionAttempt.fallbackReason) {
                val source = projectionAttempt.source
                if (source != AnalysisProjectionSource.PENDING &&
                    loggedProjectionSources.add(source)
                ) {
                    val reason = projectionAttempt.fallbackReason?.let { ", reason=$it" }.orEmpty()
                    android.util.Log.i(
                        "RustNativeBridge",
                        "Analysis live list projection source: source=$source$reason",
                    )
                }
            }

            // Retain the proven Kotlin implementation as a complete fallback if
            // the lease has expired, JNI fails, or any returned index is invalid.
            val kotlinFilteredBig = remember(r.bigFiles, query, sortMode) {
                r.bigFiles
                    .filter { AnalysisSorter.matchesSearch(it.name, query) }
                    .let { AnalysisSorter.sortBigFiles(it, sortMode) }
            }
            val filteredBig = rustLists?.bigFiles ?: kotlinFilteredBig
            val kotlinVisibleBig = remember(filteredBig) { filteredBig.take(30) }
            val visibleBigFiles = rustLists?.visibleBigFiles ?: kotlinVisibleBig

            val sanitizedDupes = remember(r.duplicateGroups) {
                r.duplicateGroups.mapNotNull { group ->
                    val distinctFiles = group.files
                        .filter { it.sizeBytes > 0L }
                        .distinctBy { it.uri.toString() }
                    if (distinctFiles.size < 2) null
                    else group.copy(files = distinctFiles)
                }
            }
            val kotlinFilteredDupeGroups = remember(sanitizedDupes, query, sortMode) {
                sanitizedDupes
                    .map { group ->
                        if (query.isBlank()) {
                            group
                        } else {
                            val keeper = group.files.firstOrNull()
                            val matching = group.files.filter {
                                AnalysisSorter.matchesSearch(it.name, query)
                            }
                            val combined = if (keeper != null && !matching.contains(keeper)) {
                                listOf(keeper) + matching
                            } else {
                                matching
                            }
                            group.copy(files = combined)
                        }
                    }
                    .filter { it.files.size >= 2 }
                    .let { AnalysisSorter.sortDuplicates(it, sortMode) }
            }
            val filteredDupeGroups = rustLists?.duplicateGroups ?: kotlinFilteredDupeGroups

            val kotlinVisibleDupeGroups = remember(filteredDupeGroups) {
                filteredDupeGroups.take(10).map { group ->
                    group.copy(files = group.files
                        .filter { it.sizeBytes > 0L }
                        .distinctBy { it.uri.toString() }
                        .take(4))
                }.filter { it.files.size >= 2 }
            }
            val visibleDupeGroups =
                rustLists?.visibleDuplicateGroups ?: kotlinVisibleDupeGroups

            val kotlinFilteredUnused = remember(r.unusedApps.apps, query, sortMode) {
                r.unusedApps.apps
                    .filter { AnalysisSorter.matchesSearch(it.label, it.packageName, query) }
                    .let { AnalysisSorter.sortUnusedApps(it, sortMode) }
            }
            val filteredUnused = rustLists?.unusedApps ?: kotlinFilteredUnused
            val kotlinVisibleUnusedApps = remember(
                filteredUnused, projectionNowMs, r.unusedApps.insufficientHistory,
            ) {
                if (r.unusedApps.insufficientHistory) emptyList()
                else {
                    val cutoff = projectionNowMs - 60L * 24 * 60 * 60 * 1000
                    filteredUnused.filter { it.lastUsedMs in 1L until cutoff }.take(15)
                }
            }
            val visibleUnusedApps = rustLists?.visibleUnusedApps ?: kotlinVisibleUnusedApps
            val unusedHistoryInsufficient =
                rustLists?.unusedHistoryInsufficient ?: r.unusedApps.insufficientHistory
            val unusedHistoryDaysAvailable =
                rustLists?.unusedHistoryDaysAvailable ?: r.unusedApps.daysOfHistoryAvailable

            val kotlinFilteredForeign = remember(r.foreignCaches, query) {
                r.foreignCaches
                    .filter { AnalysisSorter.matchesSearch(it.label, it.packageName, query) }
            }
            val filteredForeign = rustLists?.foreignCaches ?: kotlinFilteredForeign

            val anyMatches = filteredBig.isNotEmpty() ||
                    filteredDupeGroups.isNotEmpty() ||
                    filteredUnused.isNotEmpty() ||
                    filteredForeign.isNotEmpty()

            if (query.isNotBlank() && !anyMatches) {
                Spacer(Modifier.height(if (theme.id == "vgui") 16.dp else 24.dp))
                Text(
                    stringResource(R.string.analysis_no_matches),
                    color = theme.fontsSecondary,
                    fontSize = 13.sp,
                    modifier = Modifier
                        .fillMaxWidth()
                        .clip(RoundedCornerShape(12.dp))
                        .background(theme.bgSurface)
                        .padding(16.dp)
                )
                Spacer(Modifier.height(if (theme.id == "vgui") 16.dp else 24.dp))
                PrimaryButton(
                    label = stringResource(R.string.analysis_rescan),
                    theme = theme,
                    enabled = true
                ) {
                    clearSelection()
                    result = null
                }
                Spacer(Modifier.height(32.dp))
                return@Column
            }

            if (sectionAvailable(0)) {
                Spacer(Modifier.height(if (theme.id == "vgui") 16.dp else 24.dp))
                SectionLabel(stringResource(R.string.analysis_own_cache), theme)
                Spacer(Modifier.height(8.dp))
                AnalyzerRow(
                    title = stringResource(R.string.analysis_app_cache),
                    subtitle = stringResource(
                        R.string.analysis_files_count,
                        r.cache.totalFiles,
                        formatBytesSmart(r.cache.totalBytes)
                    ),
                    actionLabel = if (r.cache.totalBytes > 0)
                        stringResource(R.string.analysis_action_delete) else null,
                    theme = theme,
                    selected = false,
                    selectionMode = selectedUris.isNotEmpty(),
                    onClick = {},
                    onLongClick = {},
                    onAction = { pendingDelete = PendingDeletion.OwnCache(r.cache.totalBytes) }
                )
            }

            if (sectionAvailable(5) && filteredForeign.isNotEmpty()) {
                Spacer(Modifier.height(if (theme.id == "vgui") 16.dp else 24.dp))
                SectionLabel(stringResource(R.string.analysis_foreign_caches), theme)
                Spacer(Modifier.height(8.dp))
                filteredForeign.forEach { fc ->
                    AnalyzerRow(
                        title = fc.label,
                        subtitle = formatBytesSmart(fc.cacheBytes),
                        actionLabel = stringResource(R.string.analysis_action_open_info),
                        theme = theme,
                        selected = false,
                        selectionMode = false,
                        onClick = {},
                        onLongClick = {},
                        onAction = {
                            context.startActivity(
                                Intent(
                                    android.provider.Settings.ACTION_APPLICATION_DETAILS_SETTINGS,
                                    Uri.parse("package:${fc.packageName}")
                                ).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
                            )
                        }
                    )
                }
            }

            if (sectionAvailable(3) && filteredDupeGroups.isNotEmpty()) {
                Spacer(Modifier.height(if (theme.id == "vgui") 16.dp else 24.dp))
                SectionLabel(stringResource(R.string.analysis_duplicates), theme)
                Spacer(Modifier.height(8.dp))

                val totalWasted = rustLists?.duplicateWastedBytes
                    ?: kotlinFilteredDupeGroups.sumOf { it.wastedBytes }
                val totalDupes = rustLists?.duplicateFileCount
                    ?: kotlinFilteredDupeGroups.sumOf { it.files.size - 1 }
                val duplicateGroupCount = rustLists?.duplicateGroupCount
                    ?: kotlinFilteredDupeGroups.size

                AnalyzerRow(
                    title = stringResource(
                        R.string.analysis_dupes_summary,
                        totalDupes,
                        duplicateGroupCount
                    ),
                    subtitle = stringResource(
                        R.string.analysis_dupes_wasted,
                        formatBytesSmart(totalWasted)
                    ),
                    actionLabel = if (totalWasted > 0)
                        stringResource(R.string.analysis_action_clean) else null,
                    theme = theme,
                    selected = false,
                    selectionMode = false,
                    onClick = {},
                    onLongClick = {},
                    onAction = {
                        pendingDelete = PendingDeletion.Duplicates(
                            groups = filteredDupeGroups,
                            wastedBytes = totalWasted,
                            candidateFiles = rustLists?.duplicateDeletionFiles,
                        )
                    }
                )

                visibleDupeGroups.forEach { group ->
                    group.files.forEachIndexed { idx, f ->
                        val isSelected = selectedUris.contains(f.uri)
                        val isKeeper = idx == 0
                        AnalyzerRow(
                            title = trimFileNameForDisplay(f.name),
                            subtitle = formatBytesSmart(f.sizeBytes),
                            location = f.location,
                            keepBadge = if (isKeeper)
                                stringResource(R.string.analysis_dupes_keep_first) else null,
                            actionLabel = null,
                            thumbnailUri = f.uri,
                            isMedia = f.isMedia,
                            theme = theme,
                            selected = isSelected,
                            selectionMode = selectedUris.isNotEmpty(),
                            onClick = {
                                if (selectedUris.isNotEmpty()) toggleSelection(f.uri)
                            },
                            onLongClick = { toggleSelection(f.uri) },
                            onThumbnailClick = {
                                if (selectedUris.isEmpty()) previewFile = f
                            },
                            onAction = {}
                        )
                    }
                }
            }

            if (sectionAvailable(1) && filteredBig.isNotEmpty()) {
                Spacer(Modifier.height(if (theme.id == "vgui") 16.dp else 24.dp))
                SectionLabel(stringResource(R.string.analysis_big_files), theme)
                Spacer(Modifier.height(8.dp))
                visibleBigFiles.forEach { f ->
                    val isSelected = selectedUris.contains(f.uri)
                    var menuOpen by remember(f.uri) { mutableStateOf(false) }

                    AnalyzerRow(
                        title = trimFileNameForDisplay(f.name),
                        subtitle = formatBytesSmart(f.sizeBytes),
                        location = f.location,
                        actionLabel = if (selectedUris.isEmpty())
                            stringResource(R.string.analysis_action_delete) else null,
                        thumbnailUri = f.uri,
                        isMedia = f.isMedia,
                        theme = theme,
                        selected = isSelected,
                        selectionMode = selectedUris.isNotEmpty(),
                        onClick = {
                            if (selectedUris.isNotEmpty()) toggleSelection(f.uri)
                        },
                        onLongClick = { toggleSelection(f.uri) },
                        onThumbnailClick = {
                            if (selectedUris.isEmpty()) previewFile = f
                        },
                        onAction = { pendingDelete = PendingDeletion.SingleFile(f) },
                        onMenuClick = { menuOpen = true }
                    )

                    if (menuOpen) {
                        AnalyzerRowMenu(
                            onPreview = { previewFile = f },
                            onOpenInFiles = {
                                try {
                                    context.startActivity(
                                        Intent(Intent.ACTION_VIEW).apply {
                                            setDataAndType(f.uri, "*/*")
                                            addFlags(
                                                Intent.FLAG_ACTIVITY_NEW_TASK or
                                                        Intent.FLAG_GRANT_READ_URI_PERMISSION
                                            )
                                        }
                                    )
                                } catch (_: Exception) {
                                    CleanupManager.openDownloads(context)
                                }
                            },
                            onCopyPath = {
                                val cm = context.getSystemService(Context.CLIPBOARD_SERVICE)
                                        as ClipboardManager
                                cm.setPrimaryClip(ClipData.newPlainText("path", f.path))
                                Haptics.tap(context)
                            },
                            theme = theme,
                            onDismiss = { menuOpen = false }
                        )
                        Spacer(Modifier.height(8.dp))
                    }
                }
            }

            if (sectionAvailable(2)) {
                Spacer(Modifier.height(if (theme.id == "vgui") 16.dp else 24.dp))
                SectionLabel(stringResource(R.string.analysis_downloads), theme)
                Spacer(Modifier.height(8.dp))
                AnalyzerRow(
                    title = stringResource(R.string.analysis_downloads_count, r.downloads.count),
                    subtitle = formatBytesSmart(r.downloads.totalBytes),
                    actionLabel = stringResource(R.string.analysis_action_open_folder),
                    theme = theme,
                    selected = false,
                    selectionMode = false,
                    onClick = {},
                    onLongClick = {},
                    onAction = { CleanupManager.openDownloads(context) }
                )
            }

            if (sectionAvailable(4)) {
                Spacer(Modifier.height(if (theme.id == "vgui") 16.dp else 24.dp))
                SectionLabel(stringResource(R.string.analysis_unused_apps), theme)
                Spacer(Modifier.height(8.dp))

                when {
                    unusedHistoryInsufficient -> {
                        Column(
                            modifier = Modifier
                                .fillMaxWidth()
                                .clip(RoundedCornerShape(12.dp))
                                .background(theme.bgSurface)
                                .padding(14.dp)
                        ) {
                            Text(
                                stringResource(
                                    R.string.analysis_unused_truncated,
                                    unusedHistoryDaysAvailable
                                ),
                                color = theme.fontsSecondary,
                                fontSize = 12.sp
                            )
                        }
                    }
                    filteredUnused.isEmpty() -> {
                        Text(
                            stringResource(R.string.analysis_unused_none),
                            color = theme.fontsSecondary,
                            fontSize = 12.sp,
                            modifier = Modifier
                                .fillMaxWidth()
                                .clip(RoundedCornerShape(12.dp))
                                .background(theme.bgSurface)
                                .padding(14.dp)
                        )
                    }
                    else -> {
                        visibleUnusedApps.forEach { app ->
                            val daysAgo = (
                                (projectionNowMs - app.lastUsedMs) / (24 * 60 * 60 * 1000L)
                            ).toInt()
                            AnalyzerRow(
                                title = app.label,
                                subtitle = stringResource(R.string.analysis_last_used_days, daysAgo),
                                actionLabel = stringResource(R.string.analysis_action_open_info),
                                theme = theme,
                                selected = false,
                                selectionMode = false,
                                onClick = {},
                                onLongClick = {},
                                onAction = {
                                    context.startActivity(
                                        Intent(
                                            android.provider.Settings.ACTION_APPLICATION_DETAILS_SETTINGS,
                                            Uri.parse("package:${app.packageName}")
                                        ).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
                                    )
                                }
                            )
                        }
                    }
                }
            }

            Spacer(Modifier.height(if (theme.id == "vgui") 16.dp else 24.dp))
            PrimaryButton(
                label = stringResource(R.string.analysis_rescan),
                theme = theme,
                enabled = true
            ) {
                clearSelection()
                result = null
            }
        }

        Spacer(Modifier.height(32.dp))
    }

    previewFile?.let { file ->
        FilePreviewDialog(
            file = file,
            theme = theme,
            onDismiss = { previewFile = null },
            onDelete = { pendingDelete = PendingDeletion.SingleFile(file) }
        )
    }

    pendingDelete?.let { pd ->
        val confirm = pd.toConfirm(context)
        AlertDialog(
            onDismissRequest = { pendingDelete = null },
            title = { Text(confirm.title) },
            text = {
                Column(
                    modifier = Modifier
                        .heightIn(max = 360.dp)
                        .verticalScroll(rememberScrollState())
                ) {
                    Text(confirm.message)
                    if (confirm.filesToDelete.isNotEmpty()) {
                        Spacer(Modifier.height(12.dp))
                        Text(
                            stringResource(
                                R.string.confirm_delete_files_heading,
                                confirm.filesToDelete.size
                            ),
                            color = theme.fontsPrimary,
                            fontSize = 12.sp,
                            fontWeight = FontWeight.SemiBold
                        )
                        Spacer(Modifier.height(8.dp))
                        confirm.filesToDelete.forEach { file ->
                            Row(
                                modifier = Modifier.fillMaxWidth(),
                                verticalAlignment = Alignment.CenterVertically
                            ) {
                                Column(modifier = Modifier.weight(1f)) {
                                    Text(
                                        file.name,
                                        color = theme.fontsPrimary,
                                        fontSize = 12.sp,
                                        maxLines = 2,
                                        overflow = TextOverflow.Ellipsis
                                    )
                                    if (file.location.isNotBlank()) {
                                        Text(
                                            file.location,
                                            color = theme.fontsSecondary,
                                            fontSize = 10.sp,
                                            maxLines = 1,
                                            overflow = TextOverflow.Ellipsis
                                        )
                                    }
                                }
                                Spacer(Modifier.width(12.dp))
                                Text(
                                    formatBytesSmart(file.sizeBytes),
                                    color = theme.fontsSecondary,
                                    fontSize = 11.sp
                                )
                            }
                            Spacer(Modifier.height(6.dp))
                        }
                    }
                }
            },
            confirmButton = {
                TextButton(onClick = {
                    pendingDelete = null
                    scope.launch {
                        val confirmResult = confirm.onConfirm()
                        val deleted = confirmResult.deletedUris
                        android.util.Log.i(
                            "RustNativeBridge",
                            "Analysis deletion callback: deletedUris=${deleted.size}, resultPresent=${result != null}, leasePresent=${result?.nativeSnapshotLease != null}",
                        )
                        if (deleted.isNotEmpty()) {
                            Haptics.tap(context)

                            deleteToast = if (deleted.size == 1) {
                                context.getString(
                                    R.string.delete_toast_single,
                                    formatBytesSmart(confirmResult.freedBytes)
                                )
                            } else {
                                context.getString(
                                    R.string.delete_toast_multi,
                                    deleted.size,
                                    formatBytesSmart(confirmResult.freedBytes)
                                )
                            }

                            val updatedResult = pruneDeleted(result, deleted)
                            result = updatedResult
                            if (updatedResult != null) {
                                AnalysisResultCache.put(dupeScope, updatedResult)
                                updatedResult.nativeSnapshotLease?.finishDeletionUpdate()
                            }
                            clearSelection()
                        }
                    }
                }) {
                    Text(
                        stringResource(R.string.action_delete),
                        color = theme.consoleError
                    )
                }
            },
            dismissButton = {
                TextButton(onClick = { pendingDelete = null }) {
                    Text(
                        stringResource(R.string.action_cancel),
                        color = theme.fontsSecondary
                    )
                }
            }
        )
    }

    deleteToast?.let { msg ->
        Box(
            modifier = Modifier.fillMaxSize(),
            contentAlignment = Alignment.BottomCenter
        ) {
            Text(
                msg,
                color = theme.buttonPrimaryText,
                fontSize = 12.sp,
                fontWeight = FontWeight.Medium,
                modifier = Modifier
                    .padding(bottom = 32.dp)
                    .clip(RoundedCornerShape(20.dp))
                    .background(theme.buttonPrimaryBg.copy(alpha = 0.92f))
                    .padding(horizontal = 16.dp, vertical = 12.dp)
            )
        }
    }
}

// ------------------------------------------------------------------ helpers

private fun resolveFreedBytes(context: Context, file: BigFile): Long {
    if (file.sizeBytes > 0L) return file.sizeBytes
    return try {
        context.contentResolver.openAssetFileDescriptor(file.uri, "r")?.use { fd ->
            fd.length.takeIf { it > 0 } ?: 0L
        } ?: 0L
    } catch (_: Exception) {
        0L
    }
}

@Composable
private fun TextToggleButton(
    label: String,
    active: Boolean,
    theme: ThemeSpec,
    onClick: () -> Unit
) {
    Box(
        modifier = Modifier
            .clip(RoundedCornerShape(10.dp))
            .background(if (active) theme.buttonPrimaryBg else theme.bgSurface)
            .border(
                1.dp,
                if (active) theme.buttonPrimaryBg else theme.bevelBorder,
                RoundedCornerShape(10.dp)
            )
            .clickable(onClick = onClick)
            .padding(horizontal = 14.dp, vertical = 8.dp),
        contentAlignment = Alignment.Center
    ) {
        Text(
            label,
            color = if (active) theme.buttonPrimaryText else theme.fontsPrimary,
            fontSize = 12.sp,
            fontWeight = FontWeight.SemiBold,
            maxLines = 1
        )
    }
}

@Composable
private fun SortMenu(
    current: AnalysisSort,
    theme: ThemeSpec,
    onSelect: (AnalysisSort) -> Unit
) {
    Column(
        modifier = Modifier
            .fillMaxWidth()
            .clip(RoundedCornerShape(12.dp))
            .background(theme.bgSurface)
            .border(1.dp, theme.bevelBorder, RoundedCornerShape(12.dp))
            .padding(6.dp)
    ) {
        SortOption(
            stringResource(R.string.analysis_sort_size_desc),
            current == AnalysisSort.SIZE_DESC,
            theme
        ) { onSelect(AnalysisSort.SIZE_DESC) }
        SortOption(
            stringResource(R.string.analysis_sort_size_asc),
            current == AnalysisSort.SIZE_ASC,
            theme
        ) { onSelect(AnalysisSort.SIZE_ASC) }
        SortOption(
            stringResource(R.string.analysis_sort_name),
            current == AnalysisSort.NAME,
            theme
        ) { onSelect(AnalysisSort.NAME) }
        SortOption(
            stringResource(R.string.analysis_sort_date),
            current == AnalysisSort.DATE,
            theme
        ) { onSelect(AnalysisSort.DATE) }
    }
}

@Composable
private fun SortOption(
    label: String,
    selected: Boolean,
    theme: ThemeSpec,
    onClick: () -> Unit
) {
    Row(
        modifier = Modifier
            .fillMaxWidth()
            .clip(RoundedCornerShape(8.dp))
            .background(
                if (selected) theme.buttonPrimaryBg.copy(alpha = 0.12f) else theme.bgSurface
            )
            .clickable(onClick = onClick)
            .padding(horizontal = 12.dp, vertical = 10.dp),
        verticalAlignment = Alignment.CenterVertically
    ) {
        Text(
            label,
            color = if (selected) theme.buttonPrimaryBg else theme.fontsPrimary,
            fontSize = 13.sp,
            fontWeight = if (selected) FontWeight.SemiBold else FontWeight.Normal,
            modifier = Modifier.weight(1f)
        )
        if (selected) {
            Text(
                "✓",
                color = theme.buttonPrimaryBg,
                fontSize = 13.sp,
                fontWeight = FontWeight.Bold
            )
        }
    }
}

@Composable
private fun AnalyzerRowMenu(
    onPreview: () -> Unit,
    onOpenInFiles: () -> Unit,
    onCopyPath: () -> Unit,
    theme: ThemeSpec,
    onDismiss: () -> Unit
) {
    Column(
        modifier = Modifier
            .fillMaxWidth()
            .clip(RoundedCornerShape(12.dp))
            .background(theme.bgSurface)
            .border(1.dp, theme.bevelBorder, RoundedCornerShape(12.dp))
            .padding(6.dp)
    ) {
        MenuItem(stringResource(R.string.row_menu_preview), theme) {
            onPreview()
            onDismiss()
        }
        MenuItem(stringResource(R.string.row_menu_open_in_files), theme) {
            onOpenInFiles()
            onDismiss()
        }
        MenuItem(stringResource(R.string.row_menu_copy_path), theme) {
            onCopyPath()
            onDismiss()
        }
    }
}

@Composable
private fun MenuItem(label: String, theme: ThemeSpec, onClick: () -> Unit) {
    Row(
        modifier = Modifier
            .fillMaxWidth()
            .clip(RoundedCornerShape(8.dp))
            .clickable(onClick = onClick)
            .padding(horizontal = 12.dp, vertical = 10.dp),
        verticalAlignment = Alignment.CenterVertically
    ) {
        Text(label, color = theme.fontsPrimary, fontSize = 13.sp)
    }
}

@Composable
private fun lastScanLabel(timestampMs: Long): String {
    val timeAgo = formatTimeAgo(timestampMs)
    return when (timeAgo.unit) {
        TimeAgoUnit.NEVER -> stringResource(R.string.analysis_last_scan_never)
        TimeAgoUnit.SECONDS -> stringResource(R.string.analysis_last_scan_seconds, timeAgo.value)
        TimeAgoUnit.MINUTES -> stringResource(R.string.analysis_last_scan_minutes, timeAgo.value)
        TimeAgoUnit.HOURS -> stringResource(R.string.analysis_last_scan_hours, timeAgo.value)
        TimeAgoUnit.DAYS -> stringResource(R.string.analysis_last_scan_days, timeAgo.value)
        TimeAgoUnit.WEEKS -> stringResource(R.string.analysis_last_scan_weeks, timeAgo.value)
    }
}

private fun pruneDeleted(current: AnalysisResult?, deletedUris: Set<Uri>): AnalysisResult? {
    if (current == null) {
        android.util.Log.w(
            "RustNativeBridge",
            "Analysis deletion projection skipped: reason=result_unavailable, deletedUris=${deletedUris.size}",
        )
        return null
    }

    val deletedUriStrings = deletedUris.mapTo(HashSet<String>()) { it.toString() }
    val expectedBigFiles = current.bigFiles.filterNot { it.uri in deletedUris }
    val expectedDuplicateGroups = current.duplicateGroups.mapNotNull { group ->
        val remaining = group.files.filterNot { it.uri in deletedUris }
        if (remaining.size < 2) null else group.copy(files = remaining)
    }
    val expectedDuplicateRecordCount =
        expectedDuplicateGroups.sumOf { group -> group.files.size.toLong() }
    val expectedRecordCount = expectedBigFiles.size.toLong() +
        expectedDuplicateRecordCount +
        current.unusedApps.apps.size.toLong() +
        current.foreignCaches.size.toLong()
    fun updatedPresentation(recordCount: Long): RustAnalysisPresentationModel? =
        current.presentation?.let { presentation ->
            presentation.copy(
                recordCount = recordCount,
                sections = presentation.sections.map { section ->
                    when (section.kind) {
                        RustNativeBridge.ANALYSIS_SECTION_LARGE_FILES ->
                            section.copy(recordCount = expectedBigFiles.size.toLong())
                        RustNativeBridge.ANALYSIS_SECTION_DUPLICATES ->
                            section.copy(recordCount = expectedDuplicateRecordCount)
                        else -> section
                    }
                },
            )
        }

    val lease = current.nativeSnapshotLease
    if (lease == null) {
        android.util.Log.w(
            "RustNativeBridge",
            "Analysis deletion projection unavailable: reason=no_snapshot_lease, deletedUris=${deletedUris.size}, bigFiles=${current.bigFiles.size}, duplicateGroups=${current.duplicateGroups.size}",
        )
    }
    if (lease != null) {
        val projection = runCatching { lease.pruneDeleted(deletedUriStrings) }
            .onFailure { error ->
                android.util.Log.w(
                    "RustNativeBridge",
                    "Analysis deletion projection threw; using Kotlin fallback",
                    error,
                )
            }
            .getOrNull()

        if (projection != null) {
            val projectedBigFiles = mapProjectionIndices(
                projection.bigFileIndices,
                current.bigFiles,
            )
            val projectedDuplicateGroups = ArrayList<DuplicateGroup>(
                projection.duplicateGroups.size,
            )
            var valid = projectedBigFiles != null
            for (row in projection.duplicateGroups) {
                if (!valid || row.groupIndex !in current.duplicateGroups.indices) {
                    valid = false
                    break
                }
                val sourceGroup = current.duplicateGroups[row.groupIndex]
                val files = mapProjectionIndices(row.fileIndices, sourceGroup.files)
                if (files == null || files.size < 2) {
                    valid = false
                    break
                }
                projectedDuplicateGroups += sourceGroup.copy(files = files)
            }

            if (
                valid &&
                projectedBigFiles != null &&
                projectedBigFiles == expectedBigFiles &&
                projectedDuplicateGroups == expectedDuplicateGroups &&
                projection.recordCount == expectedRecordCount
            ) {
                android.util.Log.i(
                    "RustNativeBridge",
                    "Analysis deletion projection parity PASSED: largeFiles=${projectedBigFiles.size}, duplicateGroups=${projectedDuplicateGroups.size}, deletedUris=${deletedUris.size}, snapshot=updated",
                )
                return current.copy(
                    bigFiles = projectedBigFiles,
                    duplicateGroups = projectedDuplicateGroups,
                    presentation = updatedPresentation(projection.recordCount),
                )
            }

            android.util.Log.w(
                "RustNativeBridge",
                "Analysis deletion projection parity FAILED; using Kotlin fallback",
            )
        } else {
            android.util.Log.w(
                "RustNativeBridge",
                "Analysis deletion projection unavailable; using Kotlin fallback",
            )
        }

        // The native call may have updated the snapshot before a wire/parser
        // failure. Retire the lease so later projections cannot use stale state.
        lease.close()
    }

    return current.copy(
        bigFiles = expectedBigFiles,
        duplicateGroups = expectedDuplicateGroups,
        presentation = updatedPresentation(expectedRecordCount),
        nativeSnapshotLease = null,
    )
}

@Composable
private fun SelectionActionBar(
    count: Int,
    theme: ThemeSpec,
    onDelete: () -> Unit,
    onCancel: () -> Unit
) {
    Row(
        modifier = Modifier
            .fillMaxWidth()
            .clip(RoundedCornerShape(12.dp))
            .background(theme.buttonPrimaryBg)
            .padding(horizontal = 14.dp, vertical = 10.dp),
        verticalAlignment = Alignment.CenterVertically
    ) {
        Text(
            text = "$count " + stringResource(R.string.selection_selected),
            color = theme.buttonPrimaryText,
            fontSize = 13.sp,
            fontWeight = FontWeight.SemiBold,
            modifier = Modifier.weight(1f)
        )
        TextButton(onClick = onDelete) {
            Text(
                stringResource(R.string.action_delete),
                color = theme.buttonPrimaryText,
                fontSize = 13.sp,
                fontWeight = FontWeight.Bold
            )
        }
        TextButton(onClick = onCancel) {
            Text(
                stringResource(R.string.action_cancel),
                color = theme.buttonPrimaryText,
                fontSize = 13.sp
            )
        }
    }
}

private sealed interface PendingDeletion {
    data class OwnCache(val bytes: Long) : PendingDeletion
    data class Duplicates(
        val groups: List<DuplicateGroup>,
        val wastedBytes: Long,
        val candidateFiles: List<BigFile>? = null,
    ) : PendingDeletion
    data class SingleFile(val file: BigFile) : PendingDeletion
    data class Multi(val files: List<BigFile>) : PendingDeletion
}

private data class ConfirmResult(
    val deletedUris: Set<Uri>,
    val freedBytes: Long
)

private data class ConfirmTriple(
    val title: String,
    val message: String,
    val filesToDelete: List<BigFile> = emptyList(),
    val onConfirm: suspend () -> ConfirmResult
)

@Composable
private fun PendingDeletion.toConfirm(context: Context): ConfirmTriple = when (this) {
    is PendingDeletion.OwnCache -> ConfirmTriple(
        title = stringResource(R.string.confirm_cache_title),
        message = stringResource(R.string.confirm_cache_message, formatBytesSmart(bytes)),
        onConfirm = {
            val freed = DeletionManager.wipeOwnCache(context)
            ConfirmResult(deletedUris = emptySet(), freedBytes = freed)
        }
    )

    is PendingDeletion.Duplicates -> {
        val toDelete = candidateFiles ?: groups
            .filter { it.files.filter { f -> f.sizeBytes > 0L }.distinctBy { f -> f.uri.toString() }.size >= 2 }
            .flatMap { g ->
                g.files.filter { f -> f.sizeBytes > 0L }.distinctBy { f -> f.uri.toString() }.drop(1)
            }
        ConfirmTriple(
            title = stringResource(R.string.confirm_dupes_title),
            message = stringResource(R.string.confirm_dupes_message, formatBytesSmart(wastedBytes)),
            filesToDelete = toDelete,
            onConfirm = {
                val freedBytes = toDelete.sumOf { resolveFreedBytes(context, it) }
                DeletionManager.deleteMediaUris(context, toDelete)
                ConfirmResult(
                    deletedUris = toDelete.map { it.uri }.toSet(),
                    freedBytes = freedBytes
                )
            }
        )
    }

    is PendingDeletion.SingleFile -> ConfirmTriple(
        title = stringResource(R.string.confirm_file_title),
        message = stringResource(
            R.string.confirm_file_message,
            file.name,
            formatBytesSmart(file.sizeBytes)
        ),
        onConfirm = {
            val freedBytes = resolveFreedBytes(context, file)
            DeletionManager.deleteMediaUris(context, listOf(file))
            ConfirmResult(
                deletedUris = setOf(file.uri),
                freedBytes = freedBytes
            )
        }
    )

    is PendingDeletion.Multi -> ConfirmTriple(
        title = stringResource(R.string.confirm_multi_title, files.size),
        message = stringResource(
            R.string.confirm_multi_message,
            files.size,
            formatBytesSmart(files.sumOf { resolveFreedBytes(context, it) })
        ),
        onConfirm = {
            val freedBytes = files.sumOf { resolveFreedBytes(context, it) }
            DeletionManager.deleteMediaUris(context, files)
            ConfirmResult(
                deletedUris = files.map { it.uri }.toSet(),
                freedBytes = freedBytes
            )
        }
    )
}

@OptIn(ExperimentalFoundationApi::class)
@Composable
private fun AnalyzerRow(
    title: String,
    subtitle: String,
    actionLabel: String?,
    theme: ThemeSpec,
    thumbnailUri: Uri? = null,
    isMedia: Boolean = false,
    location: String = "",
    keepBadge: String? = null,
    selected: Boolean = false,
    selectionMode: Boolean = false,
    onClick: () -> Unit = {},
    onLongClick: () -> Unit = {},
    onThumbnailClick: (() -> Unit)? = null,
    onAction: () -> Unit = {},
    onMenuClick: (() -> Unit)? = null
) {
    Row(
        modifier = Modifier
            .fillMaxWidth()
            .clip(RoundedCornerShape(12.dp))
            .background(
                if (selected) theme.buttonPrimaryBg.copy(alpha = 0.20f) else theme.bgSurface
            )
            .then(
                if (selected)
                    Modifier.border(1.dp, theme.buttonPrimaryBg, RoundedCornerShape(12.dp))
                else Modifier
            )
            .combinedClickable(
                onClick = { if (selectionMode) onClick() },
                onLongClick = onLongClick
            )
            .padding(horizontal = 14.dp, vertical = 12.dp),
        verticalAlignment = Alignment.CenterVertically
    ) {
        if (thumbnailUri != null) {
            FileThumbnail(thumbnailUri, isMedia, theme, size = 48, onClick = onThumbnailClick)
            Spacer(Modifier.width(12.dp))
        }
        Column(Modifier.weight(1f)) {
            Text(
                title,
                color = theme.fontsPrimary,
                fontSize = 13.sp,
                fontWeight = FontWeight.Medium,
                maxLines = 1,
                softWrap = false,
                overflow = TextOverflow.Ellipsis
            )
            Spacer(Modifier.height(2.dp))
            Text(
                subtitle,
                color = theme.fontsSecondary,
                fontSize = 11.sp,
                maxLines = 1
            )
            if (location.isNotEmpty()) {
                Spacer(Modifier.height(2.dp))
                Text(
                    location,
                    color = theme.fontsSecondary.copy(alpha = 0.65f),
                    fontSize = 10.sp,
                    maxLines = 1,
                    softWrap = false,
                    overflow = TextOverflow.Ellipsis
                )
            }
        }

        if (keepBadge != null) {
            Box(
                modifier = Modifier
                    .clip(RoundedCornerShape(6.dp))
                    .background(theme.consoleSuccess.copy(alpha = 0.15f))
                    .padding(horizontal = 6.dp, vertical = 3.dp)
            ) {
                Text(
                    keepBadge,
                    color = theme.consoleSuccess,
                    fontSize = 9.sp,
                    fontWeight = FontWeight.SemiBold,
                    maxLines = 1
                )
            }
            Spacer(Modifier.width(6.dp))
        }

        if (actionLabel != null) {
            TextButton(onClick = onAction) {
                Text(actionLabel, color = theme.buttonPrimaryBg, fontSize = 12.sp)
            }
        }
        if (onMenuClick != null && !selectionMode) {
            TextButton(onClick = onMenuClick) {
                Text("⋮", color = theme.fontsSecondary, fontSize = 20.sp, fontWeight = FontWeight.Bold)
            }
        }
    }
    Spacer(Modifier.height(8.dp))
}

@Composable
private fun ScopeToggle(
    label: String,
    checked: Boolean,
    theme: ThemeSpec,
    onToggle: (Boolean) -> Unit
) {
    Row(
        modifier = Modifier
            .fillMaxWidth()
            .clip(RoundedCornerShape(8.dp))
            .clickable { onToggle(!checked) }
            .padding(10.dp),
        verticalAlignment = Alignment.CenterVertically
    ) {
        Text(label, color = theme.fontsPrimary, fontSize = 13.sp, modifier = Modifier.weight(1f))
        ThemeSwitch(
            checked = checked,
            theme = theme,
            onCheckedChange = onToggle
        )
    }
}

@Composable
private fun MinSizeRow(value: Long, theme: ThemeSpec, onChange: (Long) -> Unit) {
    val steps = listOf(64L, 4L * 1024, 64L * 1024, 512L * 1024, 1L * 1024 * 1024)
    Row(
        modifier = Modifier
            .fillMaxWidth()
            .padding(10.dp),
        verticalAlignment = Alignment.CenterVertically
    ) {
        Text(
            stringResource(R.string.analysis_scope_min_size, formatBytesSmart(value)),
            color = theme.fontsPrimary,
            fontSize = 13.sp,
            modifier = Modifier.weight(1f)
        )
        TextButton(onClick = {
            val idx = steps.indexOfFirst { it > value }
            val next = if (idx < 0) steps.first() else steps[idx]
            onChange(next)
        }) {
            Text("+", color = theme.fontsLinks, fontSize = 16.sp)
        }
    }
}

private fun scopeSummary(context: Context, scope: DuplicateScope): String {
    val parts = buildList {
        if (scope.includeImages) add("img")
        if (scope.includeVideos) add("vid")
        if (scope.includeAudio) add("aud")
        if (scope.includeDownloads) add("dl")
        if (scope.includeInternal) add("int")
        if (scope.includeSdCard) add("sd")
    }
    return if (parts.isEmpty()) context.getString(R.string.unavailable)
    else parts.joinToString(" + ")
}

private suspend fun scanEverything(
    context: Context,
    scope: DuplicateScope,
    onProgress: (Float, String) -> Unit
): AnalysisResult {
    // Diagnostic lifecycle only: Kotlin remains authoritative for all data and
    // publication. Cancellation is forwarded even while a synchronous Android
    // query is in progress; the next boundary then rejects further stages.
    val analysisRun = if (BuildConfig.RUST_ANDROID_ENABLED) {
        RustNativeBridge.createAnalysisRun().also { handle ->
            if (handle <= 0L) {
                android.util.Log.w("RustNativeBridge", "Analysis run lifecycle unavailable")
            } else {
                android.util.Log.i("RustNativeBridge", "Analysis run started: handle=$handle")
            }
        }
    } else 0L
    val snapshotGeneratedAtMs = System.currentTimeMillis()
    val snapshotHandle = if (analysisRun > 0L) {
        runCatching { RustNativeBridge.createAnalysisSnapshot(snapshotGeneratedAtMs) }
            .onFailure { error ->
                android.util.Log.w("RustNativeBridge", "Analysis snapshot creation failed", error)
            }
            .getOrDefault(0L)
    } else 0L
    var retainSnapshotHandle = false

    if (snapshotHandle > 0L) {
        val permissionStatus = runCatching {
            RustNativeBridge.setAnalysisSnapshotPermissions(
                snapshotHandle, StorageAnalyzer.hasAllFilesAccess(),
                UnusedAppsFinder.hasUsageAccess(context),
            )
        }.onFailure { error ->
            android.util.Log.w("RustNativeBridge", "Analysis snapshot permissions write threw", error)
        }.getOrDefault(RustNativeBridge.STATUS_INTERNAL_ERROR)
        if (permissionStatus == RustNativeBridge.STATUS_OK) {
            android.util.Log.i("RustNativeBridge", "Analysis snapshot created: handle=$snapshotHandle")
        } else {
            android.util.Log.w("RustNativeBridge", "Analysis snapshot permissions write failed: status=$permissionStatus")
        }
    }

    fun recordSnapshotSection(section: String, write: () -> Int) {
        if (snapshotHandle <= 0L) return
        val status = runCatching(write).onFailure { error ->
            android.util.Log.w("RustNativeBridge", "Analysis snapshot section write threw: section=$section", error)
        }.getOrDefault(RustNativeBridge.STATUS_INTERNAL_ERROR)
        if (status == RustNativeBridge.STATUS_OK) {
            android.util.Log.i("RustNativeBridge", "Analysis snapshot section committed: section=$section")
        } else {
            android.util.Log.w("RustNativeBridge", "Analysis snapshot section write failed: section=$section status=$status")
        }
    }

    val currentJob = kotlinx.coroutines.currentCoroutineContext().job
    val cancellationRegistration = if (analysisRun > 0L) {
        currentJob.invokeOnCompletion { cause ->
            if (cause is kotlinx.coroutines.CancellationException) {
                RustNativeBridge.cancelAnalysisRun(analysisRun)
            }
        }
    } else null

    suspend fun <T> trackedStage(
        stage: Int,
        commitSnapshot: (T) -> Unit = {},
        operation: suspend () -> T,
    ): T {
        if (analysisRun > 0L) {
            val status = RustNativeBridge.beginAnalysisStage(analysisRun, stage)
            if (status != RustNativeBridge.STATUS_OK) {
                android.util.Log.w(
                    "RustNativeBridge",
                    "Analysis stage begin diagnostic rejected: stage=$stage status=$status"
                )
            }
        }
        kotlinx.coroutines.currentCoroutineContext().ensureActive()
        val value = operation()
        kotlinx.coroutines.currentCoroutineContext().ensureActive()
        // Commit the completed data to Rust before advancing the native run
        // lifecycle. Snapshot writes are best-effort and cannot replace Kotlin.
        commitSnapshot(value)
        kotlinx.coroutines.currentCoroutineContext().ensureActive()
        if (analysisRun > 0L) {
            val status = RustNativeBridge.completeAnalysisStage(analysisRun, stage)
            if (status != RustNativeBridge.STATUS_OK) {
                android.util.Log.w(
                    "RustNativeBridge",
                    "Analysis stage completion diagnostic rejected: stage=$stage status=$status"
                )
            } else {
                val progress = RustNativeBridge.analysisRunProgress(analysisRun)
                if (progress == null || progress.size != 5) {
                    android.util.Log.w("RustNativeBridge", "Analysis run progress unavailable after stage=$stage")
                } else {
                    android.util.Log.i(
                        "RustNativeBridge",
                        "Analysis run stage completed: stage=$stage, completed=${progress[3]}/${progress[4]}, status=${progress[1]}"
                    )
                }
            }
        }
        return value
    }

    try {
        onProgress(0f, context.getString(R.string.analysis_progress_own_cache))
        val cacheAcquisition = trackedStage(
            RustNativeBridge.ANALYSIS_STAGE_OWN_CACHE,
            commitSnapshot = { value ->
                recordSnapshotSection("own_cache") {
                    RustNativeBridge.writeAnalysisSnapshotCache(snapshotHandle, value)
                }
            },
        ) {
            StorageAnalyzer.ownCacheAcquisition(context)
        }
        val cache = cacheAcquisition.data ?: CacheInfo(0L, 0, 0L, 0)

        onProgress(0.15f, context.getString(R.string.analysis_progress_big))
        val bigAcquisition = trackedStage(
            RustNativeBridge.ANALYSIS_STAGE_LARGE_FILES,
            commitSnapshot = { value ->
                recordSnapshotSection("large_files") {
                    RustNativeBridge.writeAnalysisSnapshotLargeFiles(snapshotHandle, value)
                }
            },
        ) {
            StorageAnalyzer.bigFilesAcquisition(context, scope = scope)
        }
        val big = bigAcquisition.data.orEmpty()

        onProgress(0.35f, context.getString(R.string.analysis_progress_downloads))
        val downloadsAcquisition = trackedStage(
            RustNativeBridge.ANALYSIS_STAGE_DOWNLOADS,
            commitSnapshot = { value ->
                recordSnapshotSection("downloads") {
                    RustNativeBridge.writeAnalysisSnapshotDownloads(snapshotHandle, value)
                }
            },
        ) {
            StorageAnalyzer.downloadsInfoAcquisition(context)
        }
        val downloads = downloadsAcquisition.data ?: DownloadsInfo(0, 0L, 0L)

        onProgress(0.5f, context.getString(R.string.analysis_progress_dupes))
        val duplicatesAcquisition = trackedStage(
            RustNativeBridge.ANALYSIS_STAGE_DUPLICATES,
            commitSnapshot = { acquisition ->
                recordSnapshotSection("duplicates") {
                    RustNativeBridge.writeAnalysisSnapshotDuplicates(snapshotHandle, acquisition)
                }
            },
        ) {
            val acquisition = DuplicateFinder.findDuplicatesAcquisition(
                context = context,
                scope = scope,
                onProgress = { scanned, total ->
                    val sub = if (total > 0) scanned.toFloat() / total else 0f
                    onProgress(
                        0.5f + 0.35f * sub,
                        context.getString(R.string.analysis_progress_dupes) + " $scanned/$total"
                    )
                }
            )
            val groups = acquisition.data?.mapNotNull { group ->
                val distinctFiles = group.files
                    .filter { it.sizeBytes > 0L }
                    .distinctBy { it.uri.toString() }
                if (distinctFiles.size < 2) null else group.copy(files = distinctFiles)
            }
            if (groups == null) acquisition
            else when (acquisition.status) {
                AnalysisSectionStatus.NOT_RUN -> AnalysisAcquisition.notRun()
                AnalysisSectionStatus.COMPLETE -> AnalysisAcquisition.complete(groups)
                AnalysisSectionStatus.PARTIAL -> AnalysisAcquisition.partial(groups, acquisition.failedItems)
                AnalysisSectionStatus.PERMISSION_DENIED -> AnalysisAcquisition.permissionDenied()
                AnalysisSectionStatus.UNSUPPORTED -> AnalysisAcquisition.unsupported()
                AnalysisSectionStatus.FAILED -> AnalysisAcquisition.failed(groups)
            }
        }
        android.util.Log.i(
            "RustNativeBridge",
            "Duplicate acquisition: status=${duplicatesAcquisition.status}, " +
                "groups=${duplicatesAcquisition.data?.size ?: 0}, " +
                "failedItems=${duplicatesAcquisition.failedItems}"
        )
        val dupes = duplicatesAcquisition.data.orEmpty()

        onProgress(0.88f, context.getString(R.string.analysis_progress_unused))
        val unusedAcquisition = trackedStage(
            RustNativeBridge.ANALYSIS_STAGE_UNUSED_APPS,
            commitSnapshot = { value ->
                recordSnapshotSection("unused_apps") {
                    RustNativeBridge.writeAnalysisSnapshotUnusedApps(snapshotHandle, value)
                }
            },
        ) {
            UnusedAppsFinder.findUnusedAcquisition(context, 60)
        }
        android.util.Log.i(
            "RustNativeBridge",
            "Unused-app acquisition: status=${unusedAcquisition.status}, " +
                "entries=${unusedAcquisition.data?.apps?.size ?: 0}, " +
                "failedItems=${unusedAcquisition.failedItems}"
        )
        val unused = unusedAcquisition.data
            ?: UnusedAppsResult(emptyList(), insufficientHistory = false, daysOfHistoryAvailable = 365)

        onProgress(0.95f, context.getString(R.string.analysis_progress_foreign))
        val foreignAcquisition = trackedStage(
            RustNativeBridge.ANALYSIS_STAGE_FOREIGN_CACHES,
            commitSnapshot = { value ->
                recordSnapshotSection("foreign_caches") {
                    RustNativeBridge.writeAnalysisSnapshotForeignCaches(snapshotHandle, value)
                }
            },
        ) {
            StorageAnalyzer.foreignCachesAcquisition(context)
        }
        val foreign = foreignAcquisition.data.orEmpty()

        kotlinx.coroutines.currentCoroutineContext().ensureActive()
        if (analysisRun > 0L) {
            val status = RustNativeBridge.finishAnalysisRun(analysisRun)
            if (status == RustNativeBridge.STATUS_OK) {
                android.util.Log.i("RustNativeBridge", "Analysis run lifecycle PASSED: stages=6")
            } else {
                android.util.Log.w(
                    "RustNativeBridge",
                    "Analysis run finish diagnostic rejected: status=$status"
                )
            }
        }

        onProgress(1f, context.getString(R.string.analysis_progress_done))
        var result = AnalysisResult(
            cache = cache,
            bigFiles = big,
            downloads = downloads,
            duplicateGroups = dupes,
            unusedApps = unused,
            foreignCaches = foreign,
            hasAllFilesAccess = StorageAnalyzer.hasAllFilesAccess(),
            hasUsageAccess = UnusedAppsFinder.hasUsageAccess(context)
        )
        if (snapshotHandle > 0L) {
            val snapshot = runCatching {
                RustNativeBridge.validateAnalysisSnapshot(
                    snapshotHandle, result, snapshotGeneratedAtMs,
                    downloadsAcquisition, foreignAcquisition,
                    cacheAcquisition = cacheAcquisition,
                    largeFilesAcquisition = bigAcquisition,
                    unusedAppsAcquisition = unusedAcquisition,
                    duplicatesAcquisition = duplicatesAcquisition,
                )
            }.onFailure { error ->
                android.util.Log.w("RustNativeBridge", "Analysis snapshot parity check threw", error)
            }.getOrNull()
            if (snapshot == null) {
                android.util.Log.w("RustNativeBridge", "Analysis snapshot incremental parity FAILED: readback did not match the Kotlin result")
            } else {
                android.util.Log.i(
                    "RustNativeBridge",
                    "Analysis snapshot incremental round-trip PASSED: sections=${snapshot[1]}, " +
                        "records=${snapshot[3]}, fullyComplete=${snapshot[2]}, readback=matched"
                )
                val projectionComparisons = runCatching {
                    RustNativeBridge.validateAnalysisListProjectionSuite(
                        snapshotHandle, result, System.currentTimeMillis(),
                    )
                }.onFailure { error ->
                    android.util.Log.w(
                        "RustNativeBridge", "Analysis list projection parity check threw", error,
                    )
                }.getOrNull()
                if (projectionComparisons != null) {
                    android.util.Log.i(
                        "RustNativeBridge",
                        "Analysis list projection parity PASSED: comparisons=$projectionComparisons, " +
                            "sortModes=4, queries=${projectionComparisons / 4}, snapshot=shared"
                    )
                } else {
                    android.util.Log.w(
                        "RustNativeBridge",
                        "Analysis list projection parity FAILED: comparison suite did not match"
                    )
                }
                val presentationMatched = runCatching {
                    RustNativeBridge.validateAnalysisPresentationProjection(snapshotHandle)
                }.onFailure { error ->
                    android.util.Log.w(
                        "RustNativeBridge", "Analysis presentation JNI parity check threw", error,
                    )
                }.getOrDefault(false)
                if (presentationMatched) {
                    val presentation = runCatching {
                        RustNativeBridge.readAnalysisPresentation(snapshotHandle)
                    }.onFailure { error ->
                        android.util.Log.w(
                            "RustNativeBridge", "Analysis presentation model read threw", error,
                        )
                    }.getOrNull()
                    if (presentation != null) {
                        // Only publish Rust metadata after the independent snapshot
                        // readback has confirmed every transferred field.
                        val snapshotLease = if (projectionComparisons != null) {
                            RustNativeBridge.retainAnalysisSnapshot(snapshotHandle)
                        } else {
                            null
                        }
                        result = result.copy(
                            hasAllFilesAccess = presentation.hasAllFilesAccess,
                            hasUsageAccess = presentation.hasUsageAccess,
                            presentation = presentation,
                            nativeSnapshotLease = snapshotLease,
                        )
                        if (snapshotLease != null) retainSnapshotHandle = true
                        android.util.Log.i(
                            "RustNativeBridge",
                            "Analysis presentation JNI parity PASSED: sections=6, snapshot=shared, " +
                                "consumed=1, projectionLease=${snapshotLease != null}, " +
                                "availableSections=${result.availableSectionCount}, " +
                                "fullyComplete=${result.fullyComplete}, records=${result.totalRecordCount}"
                        )
                    } else {
                        android.util.Log.w(
                            "RustNativeBridge",
                            "Analysis presentation JNI parity FAILED: validated model could not be read"
                        )
                    }
                } else {
                    android.util.Log.w(
                        "RustNativeBridge",
                        "Analysis presentation JNI parity FAILED: transferred model did not match snapshot readback"
                    )
                }
            }
        }
        return result
    } catch (cancelled: kotlinx.coroutines.CancellationException) {
        throw cancelled
    } catch (error: Throwable) {
        if (analysisRun > 0L) RustNativeBridge.failAnalysisRun(analysisRun)
        throw error
    } finally {
        cancellationRegistration?.dispose()
        if (snapshotHandle > 0L && !retainSnapshotHandle) {
            runCatching { RustNativeBridge.destroyAnalysisSnapshot(snapshotHandle) }
                .onFailure { error ->
                    android.util.Log.w("RustNativeBridge", "Analysis snapshot cleanup failed", error)
                }
        }
        if (analysisRun > 0L) {
            runCatching { RustNativeBridge.destroyAnalysisRun(analysisRun) }
                .onFailure { error ->
                    android.util.Log.w("RustNativeBridge", "Analysis run cleanup failed", error)
                }
        }
    }
}