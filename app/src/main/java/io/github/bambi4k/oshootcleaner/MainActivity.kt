package io.github.bambi4k.oshootcleaner

import android.content.Context
import android.content.res.Configuration
import android.graphics.Color as AndroidColor
import android.os.Build
import android.os.ParcelFileDescriptor
import android.os.Bundle
import android.util.Log
import android.view.WindowInsetsController
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.compose.animation.animateColorAsState
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.animation.core.tween
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.selection.selectable
import androidx.compose.foundation.gestures.awaitEachGesture
import androidx.compose.foundation.gestures.awaitFirstDown
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.pager.HorizontalPager
import androidx.compose.foundation.pager.rememberPagerState
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.BatteryFull
import androidx.compose.material.icons.filled.Dashboard
import androidx.compose.material.icons.filled.Lock
import androidx.compose.material.icons.filled.Search
import androidx.compose.material.icons.filled.Settings
import androidx.compose.material.icons.filled.Speed
import androidx.compose.material.icons.filled.Storage
import androidx.compose.material3.Icon
import androidx.compose.material3.Scaffold
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.runtime.snapshotFlow
import androidx.compose.ui.Alignment
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.core.splashscreen.SplashScreen.Companion.installSplashScreen
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.LifecycleEventObserver
import androidx.lifecycle.repeatOnLifecycle
import androidx.lifecycle.compose.LocalLifecycleOwner
import androidx.work.ExistingPeriodicWorkPolicy
import androidx.work.PeriodicWorkRequestBuilder
import androidx.work.WorkManager
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.distinctUntilChanged
import kotlinx.coroutines.launch
import java.util.Locale
import java.util.concurrent.TimeUnit

enum class AppTab(val labelRes: Int, val icon: ImageVector) {
    DASHBOARD(R.string.tab_dashboard, Icons.Filled.Dashboard),
    ANALYSIS(R.string.tab_analysis, Icons.Filled.Search),
    PERFORMANCE(R.string.tab_performance, Icons.Filled.Speed),
    STORAGE(R.string.tab_storage, Icons.Filled.Storage),
    BATTERY(R.string.tab_battery, Icons.Filled.BatteryFull),
    PERMISSIONS(R.string.tab_permissions, Icons.Filled.Lock),
    SETTINGS(R.string.tab_settings, Icons.Filled.Settings)
}

class MainActivity : ComponentActivity() {

    /**
     * Exercises the native handle lifecycle only in opt-in Rust-enabled APKs.
     * This is a bridge smoke test, not a production scan.
     */
    private fun runRustSessionLifecycleSmokeTest() {
        var handle = 0L
        try {
            handle = RustNativeBridge.createSession()
            check(handle > 0L) { "nativeCreateSession returned an invalid handle" }

            val initial = checkNotNull(RustNativeBridge.sessionProgress(handle)) {
                "nativeSessionProgress returned null for a new session"
            }
            check(initial.status == 1) { "expected RUNNING status, got ${initial.status}" }
            check(initial.stage == 0) { "expected NONE stage, got ${initial.stage}" }
            check(initial.totalStages == 4L) {
                "expected four scan stages, got ${initial.totalStages}"
            }

            check(RustNativeBridge.cancelSession(handle) == RustNativeBridge.STATUS_OK) {
                "nativeCancelSession failed"
            }
            val cancelling = checkNotNull(RustNativeBridge.sessionProgress(handle)) {
                "progress unavailable after cancellation request"
            }
            check(cancelling.status == 2) {
                "expected CANCELLING status, got ${cancelling.status}"
            }

            val destroyedHandle = handle
            check(RustNativeBridge.destroySession(destroyedHandle) == RustNativeBridge.STATUS_OK) {
                "nativeDestroySession failed"
            }
            handle = 0L
            check(RustNativeBridge.sessionProgress(destroyedHandle) == null) {
                "destroyed native session unexpectedly remained accessible"
            }
            Log.i("RustNativeBridge", "JNI session lifecycle smoke test PASSED")
        } catch (error: Throwable) {
            Log.e("RustNativeBridge", "JNI session lifecycle smoke test FAILED", error)
            if (handle > 0L) {
                val destroyStatus = runCatching {
                    RustNativeBridge.destroySession(handle)
                }.getOrDefault(RustNativeBridge.STATUS_INTERNAL_ERROR)
                if (destroyStatus != RustNativeBridge.STATUS_OK) {
                    Log.e(
                        "RustNativeBridge",
                        "Failed to clean up smoke-test session: status=$destroyStatus"
                    )
                }
            }
        }
    }


    /**
     * Exercises the metadata-only candidate JNI method with deterministic
     * synthetic rows. This does not query MediaStore or open file content.
     */
    private fun runRustCandidateGroupingSmokeTest() {
        try {
            val groups = RustNativeBridge.buildDuplicateCandidates(
                canonicalKeys = arrayOf(
                    "media://fixture/1",
                    "media://fixture/2",
                    "media://fixture/3",
                    "media://fixture/4",
                    "media://fixture/5",
                    "media://fixture/6",
                ),
                displayNames = arrayOf(
                    "holiday.jpg",
                    "holiday copy.jpg",
                    "holiday.png",
                    ".hidden.jpg",
                    "   ",
                    "holiday.jpg",
                ),
                locations = Array(6) { "DCIM/Camera" },
                sizes = longArrayOf(4096, 4096, 4096, 4096, 4096, 8192),
                modifiedTimes = LongArray(6) { 1_700_000_000_000L + it },
                minimumSizeBytes = 64L,
            )
            check(groups != null) { "nativeBuildDuplicateCandidates returned null" }
            check(groups.size == 1) { "expected one candidate group, got ${groups.size}" }
            check(groups[0].sizeBytes == 4096L) {
                "unexpected candidate size: ${groups[0].sizeBytes}"
            }
            check(groups[0].fileIndices.contentEquals(intArrayOf(0, 1))) {
                "unexpected original indices: ${groups[0].fileIndices.contentToString()}"
            }
            Log.i("RustNativeBridge", "JNI duplicate candidate smoke test PASSED")
        } catch (error: Throwable) {
            Log.e("RustNativeBridge", "JNI duplicate candidate smoke test FAILED", error)
        }
    }

    /**
     * Exercises the Android descriptor ownership boundary using a private
     * temporary file. The native method must consume and close the detached fd.
     */
    private fun runRustDescriptorFingerprintSmokeTest() {
        val file = java.io.File(cacheDir, "rust-descriptor-smoke.bin")
        try {
            val payload = ByteArray(4096) { index -> (index % 251).toByte() }
            file.writeBytes(payload)
            val descriptor = ParcelFileDescriptor.open(
                file,
                ParcelFileDescriptor.MODE_READ_ONLY
            )
            val detachedFd = descriptor.detachFd()
            val fingerprint = RustNativeBridge.fingerprintDetachedDescriptor(
                fd = detachedFd,
                expectedSize = payload.size.toLong()
            )
            check(fingerprint != null && fingerprint.matches(Regex("[0-9a-f]{64}"))) {
                "native descriptor fingerprint returned an invalid digest"
            }
            Log.i(
                "RustNativeBridge",
                "JNI detached descriptor fingerprint smoke test PASSED"
            )
        } catch (error: Throwable) {
            Log.e(
                "RustNativeBridge",
                "JNI detached descriptor fingerprint smoke test FAILED",
                error
            )
        } finally {
            file.delete()
        }
    }


    /**
     * Exercises the complete JNI content verifier with deterministic local
     * files. The large files share their head/tail fingerprint but differ in
     * the middle, so only full SHA-256 can reject false matches. A second
     * small-file group verifies multi-group result assembly and exact matching.
     */
    private fun runRustContentVerificationFixtureTest() {
        val fixtureDir = java.io.File(cacheDir, "rust-content-verification-fixtures")
        val fixtureFiles = (0 until 8).map { index ->
            java.io.File(fixtureDir, "fixture-$index.bin")
        }
        var handle = 0L
        try {
            check(fixtureDir.mkdirs() || fixtureDir.isDirectory) {
                "could not create native verification fixture directory"
            }

            val largeSize = 300_000
            fun largePayload(middleByte: Byte): ByteArray =
                ByteArray(largeSize) { index ->
                    if (index in 65_536 until (largeSize - 65_536)) {
                        middleByte
                    } else {
                        (index % 251).toByte()
                    }
                }

            val smallSize = 16 * 1024
            val smallDuplicate = ByteArray(smallSize) { index -> (index % 239).toByte() }
            val smallDifferent = smallDuplicate.copyOf().also {
                it[smallSize / 2] = (it[smallSize / 2].toInt() xor 0x7f).toByte()
            }

            fixtureFiles[0].writeBytes(largePayload(0x11))
            fixtureFiles[1].writeBytes(largePayload(0x22))
            fixtureFiles[2].writeBytes(largePayload(0x33))
            fixtureFiles[3].writeBytes(largePayload(0x33))
            fixtureFiles[4].writeBytes(smallDuplicate)
            fixtureFiles[5].writeBytes(smallDuplicate)
            fixtureFiles[6].writeBytes(smallDifferent)
            fixtureFiles[7].writeBytes(ByteArray(8 * 1024) { (it % 197).toByte() })

            val sizes = LongArray(fixtureFiles.size) { fixtureFiles[it].length() }
            val candidates = listOf(
                RustNativeCandidateGroup(largeSize.toLong(), intArrayOf(0, 1, 2, 3)),
                RustNativeCandidateGroup(smallSize.toLong(), intArrayOf(4, 5, 6)),
            )

            handle = RustNativeBridge.createVerificationSession()
            check(handle > 0L) { "native verification session creation failed" }

            val result = checkNotNull(
                RustNativeBridge.verifyDuplicateCandidates(
                    handle = handle,
                    sizes = sizes,
                    candidates = candidates,
                    descriptorProvider = RustNativeDescriptorProvider { index ->
                        if (index !in fixtureFiles.indices) {
                            -1
                        } else {
                            runCatching {
                                ParcelFileDescriptor.open(
                                    fixtureFiles[index],
                                    ParcelFileDescriptor.MODE_READ_ONLY
                                ).use { descriptor -> descriptor.detachFd() }
                            }.getOrDefault(-1)
                        }
                    }
                )
            ) { "native content verifier returned null for deterministic fixtures" }

            check(result.isComplete) {
                "native content verifier incomplete: status=${result.status}, failures=${result.failureCount}"
            }
            check(result.groups.size == 2) {
                "expected two verified groups, got ${result.groups.size}"
            }

            fun groupSignature(group: RustNativeVerifiedGroup): String =
                group.sizeBytes.toString() + ":" +
                    group.fileIndices.sorted().joinToString(",")

            val actual = result.groups.map(::groupSignature).toSet()
            val expected = setOf(
                "${largeSize}:2,3",
                "${smallSize}:4,5",
            )
            check(actual == expected) {
                "unexpected verified groups: expected=$expected, actual=$actual"
            }
            check(result.processedOperations == 11L && result.totalOperations == 11L) {
                "expected 11 fingerprint/full-hash operations, got " +
                    "${result.processedOperations}/${result.totalOperations}"
            }

            Log.i(
                "RustNativeBridge",
                "JNI deterministic content verification fixtures PASSED: " +
                    "largeFullHash=true, falseMatchesRejected=true, groups=2, operations=11"
            )
        } catch (error: Throwable) {
            Log.e(
                "RustNativeBridge",
                "JNI deterministic content verification fixtures FAILED",
                error
            )
        } finally {
            if (handle > 0L) {
                runCatching { RustNativeBridge.destroySession(handle) }
            }
            fixtureFiles.forEach { it.delete() }
            fixtureDir.delete()
        }
    }

    /**
     * Verifies that a descriptor-provider failure is returned as an incomplete
     * native result without discarding unrelated verified groups. Kotlin must
     * therefore retain its fallback result instead of publishing this partial
     * native output.
     */
    private fun runRustProviderFailureFixtureTest() {
        val fixtureDir = java.io.File(cacheDir, "rust-provider-failure-fixture")
        val fixtureFiles = (0 until 4).map { index ->
            java.io.File(fixtureDir, "failure-$index.bin")
        }
        var handle = 0L
        try {
            check(fixtureDir.mkdirs() || fixtureDir.isDirectory) {
                "could not create provider-failure fixture directory"
            }
            val payload = ByteArray(4096) { index -> (index % 251).toByte() }
            fixtureFiles.forEach { it.writeBytes(payload) }

            handle = RustNativeBridge.createVerificationSession()
            check(handle > 0L) { "native verification session creation failed" }

            val result = checkNotNull(
                RustNativeBridge.verifyDuplicateCandidates(
                    handle = handle,
                    sizes = LongArray(fixtureFiles.size) { fixtureFiles[it].length() },
                    candidates = listOf(
                        RustNativeCandidateGroup(4096L, intArrayOf(0, 1)),
                        RustNativeCandidateGroup(4096L, intArrayOf(2, 3)),
                    ),
                    descriptorProvider = RustNativeDescriptorProvider { index ->
                        if (index == 3) {
                            -1
                        } else {
                            runCatching {
                                ParcelFileDescriptor.open(
                                    fixtureFiles[index],
                                    ParcelFileDescriptor.MODE_READ_ONLY
                                ).use { descriptor -> descriptor.detachFd() }
                            }.getOrDefault(-1)
                        }
                    }
                )
            ) { "native verifier returned null for provider-failure fixture" }

            check(result.status == RustNativeBridge.STATUS_IO_FAILURE) {
                "expected IO_FAILURE, got status=${result.status}"
            }
            check(result.failureCount == 1) {
                "expected one provider failure, got ${result.failureCount}"
            }
            check(result.groups.size == 1) {
                "expected one unaffected verified group, got ${result.groups.size}"
            }
            check(result.groups.single().fileIndices.sorted() == listOf(0, 1)) {
                "unexpected partial native group: " +
                    result.groups.single().fileIndices.contentToString()
            }
            check(!result.isComplete) {
                "provider failure must not be reported as a complete native result"
            }
            check(result.processedOperations == 4L && result.totalOperations == 4L) {
                "expected 4/4 operations, got " +
                    "${result.processedOperations}/${result.totalOperations}"
            }
            val progress = checkNotNull(RustNativeBridge.sessionProgress(handle)) {
                "session progress unavailable after provider failure"
            }
            check(progress.status == 4 && progress.completedStages == 4L) {
                "expected completed lifecycle with partial failures, " +
                    "got status=${progress.status}, stages=${progress.completedStages}"
            }

            Log.i(
                "RustNativeBridge",
                "JNI provider failure fixture PASSED: ioFailure=true, " +
                    "failureCount=1, unaffectedGroups=1, partialResultRejected=true"
            )
        } catch (error: Throwable) {
            Log.e("RustNativeBridge", "JNI provider failure fixture FAILED", error)
        } finally {
            if (handle > 0L) {
                runCatching { RustNativeBridge.destroySession(handle) }
            }
            fixtureFiles.forEach { it.delete() }
            fixtureDir.delete()
        }
    }

    /**
     * Cancels the native session re-entrantly from the descriptor callback.
     * The verifier must stop at its next checkpoint and must not encode a
     * partial result as a completed scan.
     */
    private fun runRustCancellationFixtureTest() {
        val fixtureDir = java.io.File(cacheDir, "rust-cancellation-fixture")
        val fixtureFile = java.io.File(fixtureDir, "cancel.bin")
        var handle = 0L
        try {
            check(fixtureDir.mkdirs() || fixtureDir.isDirectory) {
                "could not create cancellation fixture directory"
            }
            fixtureFile.writeBytes(ByteArray(4096) { index -> (index % 251).toByte() })

            handle = RustNativeBridge.createVerificationSession()
            check(handle > 0L) { "native verification session creation failed" }

            var cancellationStatus = RustNativeBridge.STATUS_INTERNAL_ERROR
            val result = RustNativeBridge.verifyDuplicateCandidates(
                handle = handle,
                sizes = longArrayOf(fixtureFile.length(), fixtureFile.length()),
                candidates = listOf(RustNativeCandidateGroup(4096L, intArrayOf(0, 1))),
                descriptorProvider = RustNativeDescriptorProvider {
                    cancellationStatus = RustNativeBridge.cancelSession(handle)
                    -1
                }
            )

            check(cancellationStatus == RustNativeBridge.STATUS_OK) {
                "native cancellation request failed: status=$cancellationStatus"
            }
            check(result == null) {
                "cancelled native verification unexpectedly returned a result"
            }
            val progress = checkNotNull(RustNativeBridge.sessionProgress(handle)) {
                "session progress unavailable after cancellation"
            }
            check(progress.status == 3 && progress.completedStages == 3L) {
                "expected cancelled verification stage, " +
                    "got status=${progress.status}, stages=${progress.completedStages}"
            }

            Log.i(
                "RustNativeBridge",
                "JNI cancellation fixture PASSED: cancelAccepted=true, " +
                    "resultDiscarded=true, completedStages=3"
            )
        } catch (error: Throwable) {
            Log.e("RustNativeBridge", "JNI cancellation fixture FAILED", error)
        } finally {
            if (handle > 0L) {
                runCatching { RustNativeBridge.destroySession(handle) }
            }
            fixtureFile.delete()
            fixtureDir.delete()
        }
    }
    override fun attachBaseContext(newBase: Context) {
        val tag = LanguageStore.get(newBase)
        if (tag == LanguageStore.SYSTEM) {
            super.attachBaseContext(newBase)
            return
        }
        val locale = Locale.forLanguageTag(tag)
        Locale.setDefault(locale)
        val config = Configuration(newBase.resources.configuration)
        config.setLocale(locale)
        super.attachBaseContext(newBase.createConfigurationContext(config))
    }

    override fun onCreate(savedInstanceState: Bundle?) {
        if (savedInstanceState == null) {
            installSplashScreen()
        }
        super.onCreate(savedInstanceState)

        // Run the native bridge smoke test only in APKs built with
        // -PbuildRustAndroid=true. Ordinary debug builds never load the .so.
        if (BuildConfig.RUST_ANDROID_ENABLED) {
            try {
                val version = RustNativeBridge.nativeBridgeVersion()
                if (version == RustNativeBridge.EXPECTED_BRIDGE_VERSION) {
                    Log.i("RustNativeBridge", "JNI smoke test PASSED: bridge version=$version")
                    runRustSessionLifecycleSmokeTest()
                    runRustCandidateGroupingSmokeTest()
                    runRustDescriptorFingerprintSmokeTest()
                    runRustContentVerificationFixtureTest()
                    runRustProviderFailureFixtureTest()
                    runRustCancellationFixtureTest()
                } else {
                    Log.e(
                        "RustNativeBridge",
                        "JNI smoke test FAILED: expected=${RustNativeBridge.EXPECTED_BRIDGE_VERSION}, actual=$version"
                    )
                }
            } catch (error: Throwable) {
                Log.e("RustNativeBridge", "JNI smoke test FAILED while loading or calling native library", error)
            }
        }
        // Register Shizuku's listeners with the system. Must run before
        // anything else touches ShizukuManager.
        ShizukuManager.init()
        window.statusBarColor = AndroidColor.BLACK
        window.navigationBarColor = AndroidColor.BLACK

        // Defer the insets adjustment until the DecorView is attached. On a
        // fresh cold start this runs immediately; on activity relaunch (e.g.
        // after a language change triggers recreate()) the DecorView isn't
        // ready yet inside onCreate, so we post it to the next frame.
        window.decorView.post {
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
                try {
                    window.insetsController?.setSystemBarsAppearance(
                        0,
                        WindowInsetsController.APPEARANCE_LIGHT_STATUS_BARS or
                                WindowInsetsController.APPEARANCE_LIGHT_NAVIGATION_BARS
                    )
                } catch (_: Throwable) {
                    // DecorView not ready — bars will use theme defaults.
                }
            } else {
                @Suppress("DEPRECATION")
                var flags = window.decorView.systemUiVisibility
                flags = flags and android.view.View.SYSTEM_UI_FLAG_LIGHT_STATUS_BAR.inv()
                flags = flags and android.view.View.SYSTEM_UI_FLAG_LIGHT_NAVIGATION_BAR.inv()
                @Suppress("DEPRECATION")
                window.decorView.systemUiVisibility = flags
            }
        }

        LastFullChargeStore.startMonitoring(this)

        setContent { CleanerApp() }

        if (AutoCleanStore.isEnabled(this)) {
            AutoCleanScheduler.setEnabled(this, true, AutoCleanStore.days(this))
        }

        try {
            val dataUsageWork = PeriodicWorkRequestBuilder<DataUsageCheckWorker>(
                6, TimeUnit.HOURS
            ).build()

            WorkManager.getInstance(this).enqueueUniquePeriodicWork(
                "data_usage_check",
                ExistingPeriodicWorkPolicy.KEEP,
                dataUsageWork
            )
        } catch (_: Throwable) {
            // WorkManager not ready — retries next launch.
        }
    }
}

@OptIn(androidx.compose.foundation.ExperimentalFoundationApi::class)
@Composable
fun CleanerApp() {
    val context = LocalContext.current
    val scope = rememberCoroutineScope()
    var theme by remember { mutableStateOf(ThemeStore.getSelectedTheme(context)) }

    val prefs = remember {
        context.getSharedPreferences("oh_shoot_prefs", Context.MODE_PRIVATE)
    }

    val initialTab = remember {
        val seen = prefs.getBoolean("seen_permissions", false)
        if (seen) AppTab.DASHBOARD else AppTab.PERMISSIONS
    }

    val pagerState = rememberPagerState(
        initialPage = initialTab.ordinal,
        pageCount = { AppTab.entries.size }
    )

    DisposableEffect(pagerState) {
        TabNavigator.register(pagerState, scope)
        onDispose { TabNavigator.unregister() }
    }

    var pagerEnabled by remember { mutableStateOf(true) }

    var selectedTab by remember { mutableStateOf(initialTab) }
    LaunchedEffect(pagerState) {
        snapshotFlow { pagerState.currentPage }
            .distinctUntilChanged()
            .collect { page ->
                selectedTab = AppTab.entries[page]
            }
    }

    // When the accessibility service finishes an auto-clean session and
    // brings the user back to the app, jump the pager to Storage so they
    // see the completion summary in context.
    val automationState = CacheCleanAutomation.state
    LaunchedEffect(automationState.finished) {
        if (automationState.finished) {
            pagerState.animateScrollToPage(AppTab.STORAGE.ordinal)
        }
    }

    LaunchedEffect(Unit) {
        val activity = context as? android.app.Activity

        val hint = activity?.intent?.getStringExtra(EXTRA_OPEN_TAB)
        if (!hint.isNullOrEmpty()) {
            runCatching { AppTab.valueOf(hint) }.getOrNull()?.let {
                pagerState.scrollToPage(it.ordinal)
            }
            activity.intent.removeExtra(EXTRA_OPEN_TAB)
        }

        when (activity?.intent?.action) {
            "com.example.io.github.bambi4k.oshootcleaner.SHORTCUT_CLEAN" -> {
                CoroutineScope(Dispatchers.IO).launch {
                    runCatching {
                        CleanupManager.runQuickClean(context)
                        CleanupManager.restartBackgroundApps(context) { }
                        AnalysisPrefs.markStale(context)
                        WidgetSync.refreshCleaner(context)
                    }
                }
                pagerState.scrollToPage(AppTab.DASHBOARD.ordinal)
                activity.intent.action = null
            }
            "com.example.io.github.bambi4k.oshootcleaner.SHORTCUT_ANALYSE" -> {
                pagerState.scrollToPage(AppTab.ANALYSIS.ordinal)
                activity.intent.action = null
            }
            "com.example.io.github.bambi4k.oshootcleaner.SHORTCUT_DASHBOARD" -> {
                pagerState.scrollToPage(AppTab.DASHBOARD.ordinal)
                activity.intent.action = null
            }
        }

        prefs.edit().putBoolean("seen_permissions", true).apply()
    }

    // After an activity recreation (e.g. language change), widgets may
    // have a stale locale. Sync once the new activity is stable.
    LaunchedEffect(Unit) {
        try {
            WidgetTheme.syncLanguageIfChanged(context)
        } catch (_: Throwable) {
            // Non-fatal. Widgets will sync on the next theme change.
        }
    }

    // Single entry point for widget refresh. The WidgetTheme queue
    // coalesces rapid calls and rate-limits, so we can call this from
    // every trigger without worrying about flooding the launcher.
    fun requestWidgetSync() {
        WidgetTheme.requestSync(context)
    }

    val lifecycleOwner = LocalLifecycleOwner.current

    // Collect percentage history while the app is visible, regardless of the
    // selected pager tab. repeatOnLifecycle cancels the loop when backgrounded.
    LaunchedEffect(lifecycleOwner, context) {
        lifecycleOwner.lifecycle.repeatOnLifecycle(Lifecycle.State.RESUMED) {
            while (true) {
                runCatching {
                    BatteryTimeEstimator.compute(context.applicationContext)
                }.onFailure { error ->
                    android.util.Log.w(
                        "BatteryTrend",
                        "Foreground battery sample failed: ${error.javaClass.simpleName}",
                    )
                }
                delay(60_000L)
            }
        }
    }

    DisposableEffect(lifecycleOwner) {
        val observer = LifecycleEventObserver { _, event ->
            when (event) {
                Lifecycle.Event.ON_START -> {
                    android.util.Log.d("WidgetSync", "trigger: ON_START")
                    requestWidgetSync()
                }
                Lifecycle.Event.ON_STOP -> {
                    android.util.Log.d("WidgetSync", "trigger: ON_STOP")
                    requestWidgetSync()
                }
                else -> { /* no-op */ }
            }
        }
        lifecycleOwner.lifecycle.addObserver(observer)
        onDispose { lifecycleOwner.lifecycle.removeObserver(observer) }
    }

    fun onModeChange(mode: ThemeMode) {
        android.util.Log.d("WidgetSync", "trigger: onModeChange(${mode.name})")
        ThemeStore.setMode(context, mode)
        theme = ThemeStore.getSelectedTheme(context)
        requestWidgetSync()
    }

    fun onFlavorChange(flavor: ThemeSpec) {
        android.util.Log.d("WidgetSync", "trigger: onFlavorChange(${flavor.id})")
        if (theme.mode == ThemeMode.DAY) {
            ThemeStore.setLightFlavor(context, flavor)
        } else {
            ThemeStore.setDarkFlavor(context, flavor)
        }
        theme = flavor
        requestWidgetSync()
    }

    var showByline by remember { mutableStateOf(true) }
    LaunchedEffect(Unit) {
        delay(1100)
        showByline = false
    }
    val bylineAlpha by animateFloatAsState(
        targetValue = if (showByline) 1f else 0f,
        animationSpec = tween(durationMillis = 500),
        label = "byline"
    )
    val bylineVisible = bylineAlpha > 0.01f

    Box(modifier = Modifier.fillMaxSize()) {

        Scaffold(
            modifier = Modifier.fillMaxSize(),
            containerColor = theme.bgBase,
            bottomBar = {
                Row(
                    modifier = Modifier
                        .fillMaxWidth()
                        .background(theme.bgMantle)
                        .horizontalScroll(rememberScrollState())
                        .padding(horizontal = 4.dp, vertical = 6.dp)
                        .navigationBarsPadding(),
                    horizontalArrangement = Arrangement.Center,
                    verticalAlignment = Alignment.CenterVertically
                ) {
                    AppTab.entries.forEach { tab ->
                        val selected = selectedTab == tab
                        val label = stringResource(tab.labelRes)

                        val selectedTint = if (theme.id == "vgui") theme.fontsLinks else theme.buttonPrimaryBg
                        val idleTint = if (theme.id == "vgui") theme.accentMauve else theme.fontsSecondary
                        // Icon and label share the same tint, so animate it once.
                        val tabTint by animateColorAsState(
                            targetValue = if (selected) selectedTint else idleTint,
                            animationSpec = tween(durationMillis = 180),
                            label = "tabTint"
                        )

                        Column(
                            modifier = Modifier
                                .width(58.dp)
                                .clip(theme.cornerShape(8))
                                .background(
                                    if (selected && theme.id == "vgui") theme.bgBase
                                    else Color.Transparent
                                )
                                .selectable(
                                    selected = selected,
                                    role = Role.Tab,
                                    onClick = {
                                        scope.launch {
                                            pagerState.animateScrollToPage(tab.ordinal)
                                        }
                                    }
                                )
                                .then(
                                    if (selected && theme.id == "vgui") Modifier.vguiOutset(theme)
                                    else Modifier
                                )
                                .padding(vertical = 8.dp, horizontal = 2.dp),
                            horizontalAlignment = Alignment.CenterHorizontally
                        ) {
                            Icon(
                                tab.icon,
                                contentDescription = label,
                                tint = tabTint,
                                modifier = Modifier.size(21.dp)
                            )
                            Spacer(Modifier.height(3.dp))
                            Text(
                                text = label,
                                color = tabTint,
                                fontSize = 9.sp,
                                fontWeight = if (selected) FontWeight.Bold else FontWeight.Medium,
                                maxLines = 1,
                                softWrap = false,
                                overflow = TextOverflow.Ellipsis,
                                textAlign = TextAlign.Center
                            )
                        }
                    }
                }
            }
        ) { padding ->
            Box(
                modifier = Modifier
                    .fillMaxSize()
                    .padding(padding)
                    .background(theme.bgBase)
                    .pointerInput(Unit) {
                        awaitEachGesture {
                            val down = awaitFirstDown(requireUnconsumed = false)
                            val startX = down.position.x
                            val startY = down.position.y
                            var decision = 0

                            while (true) {
                                val event = awaitPointerEvent()
                                val change = event.changes.firstOrNull { it.id == down.id }
                                    ?: break
                                if (!change.pressed) {
                                    if (decision == 2) pagerEnabled = true
                                    break
                                }

                                if (decision == 0) {
                                    val dx = kotlin.math.abs(change.position.x - startX)
                                    val dy = kotlin.math.abs(change.position.y - startY)
                                    if (dx + dy > 14f) {
                                        decision = if (dx > dy * 1.5f) 1 else 2
                                        if (decision == 2) pagerEnabled = false
                                    }
                                }
                            }
                        }
                    }
            ) {
                HorizontalPager(
                    state = pagerState,
                    modifier = Modifier.fillMaxSize(),
                    userScrollEnabled = pagerEnabled
                ) { page ->
                    PageWithGlassEffect(
                        pagerState = pagerState,
                        page = page
                    ) {
                        when (AppTab.entries[page]) {
                            AppTab.DASHBOARD -> DashboardTab(theme)
                            AppTab.ANALYSIS -> AnalysisTab(theme)
                            AppTab.PERFORMANCE -> PerformanceTab(theme)
                            AppTab.STORAGE -> StorageTab(theme)
                            AppTab.BATTERY -> BatteryTab(theme)
                            AppTab.PERMISSIONS -> PermissionsTab(theme)
                            AppTab.SETTINGS -> SettingsTab(theme, ::onModeChange, ::onFlavorChange)
                        }
                    }
                }
            }
        }

        if (bylineVisible) {
            Box(
                modifier = Modifier
                    .fillMaxSize()
                    .background(Color(0xFF000000))
                    .graphicsLayer(alpha = bylineAlpha)
            ) {
                Box(
                    modifier = Modifier
                        .fillMaxSize()
                        .padding(bottom = 60.dp),
                    contentAlignment = Alignment.Center
                ) {
                    val logoAppearAlpha by animateFloatAsState(
                        targetValue = if (showByline) 1f else 0f,
                        animationSpec = tween(durationMillis = 350),
                        label = "logoAppear"
                    )

                    Image(
                        painter = painterResource(id = R.drawable.ic_logo_white),
                        contentDescription = null,
                        modifier = Modifier
                            .size(140.dp)
                            .graphicsLayer(alpha = logoAppearAlpha)
                    )
                }

                Column(
                    modifier = Modifier
                        .fillMaxSize()
                        .padding(bottom = 40.dp),
                    verticalArrangement = Arrangement.Bottom,
                    horizontalAlignment = Alignment.CenterHorizontally
                ) {
                    val bylineAppearAlpha by animateFloatAsState(
                        targetValue = if (showByline) 1f else 0f,
                        animationSpec = tween(
                            durationMillis = 350,
                            delayMillis = 150
                        ),
                        label = "bylineAppear"
                    )

                    Text(
                        text = stringResource(R.string.settings_about_author),
                        color = Color(0xFF6A6A6A),
                        fontSize = 12.sp,
                        fontWeight = FontWeight.Normal,
                        letterSpacing = 0.5.sp,
                        modifier = Modifier.graphicsLayer(alpha = bylineAppearAlpha)
                    )
                }
            }
        }
    }
}