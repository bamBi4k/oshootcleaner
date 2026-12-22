package io.github.bambi4k.oshootcleaner

import android.app.usage.StorageStatsManager
import android.content.Context
import android.content.Intent
import android.content.pm.ApplicationInfo
import android.content.pm.PackageManager
import android.os.Build
import android.os.storage.StorageManager

data class AppSizeEntry(
    val packageName: String,
    val label: String,
    val totalBytes: Long,
    val appBytes: Long,
    val dataBytes: Long,
    val cacheBytes: Long,
    val isUserApp: Boolean
)

object AppSizeScanner {
    private const val CACHE_TTL_MS = 120_000L

    @Volatile private var cached: List<AppSizeEntry>? = null
    @Volatile private var cachedAtMs: Long = 0L

    /**
     * Returns every installed app's on-disk footprint via StorageStatsManager.
     * Requires Usage Access. Empty list if not granted, or on Android < 8.
     *
     * The returned list includes a flag [AppSizeEntry.isUserApp] that
     * distinguishes user-installed apps (which have launcher icons and
     * are safe targets for the auto-clean automation) from system
     * services (which should never be touched by automation).
     */
    @Synchronized
    fun scanAll(context: Context): List<AppSizeEntry> {
        if (!StorageBreakdownManager.hasUsageAccess(context)) return emptyList()
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.O) return emptyList()

        val now = android.os.SystemClock.elapsedRealtime()
        cached?.let { hit ->
            if (now - cachedAtMs < CACHE_TTL_MS) return hit
        }

        val statsManager = context.getSystemService(Context.STORAGE_STATS_SERVICE)
                as StorageStatsManager
        val pm = context.packageManager
        val uuid = StorageManager.UUID_DEFAULT
        val launcherIntent = Intent(Intent.ACTION_MAIN).addCategory(Intent.CATEGORY_LAUNCHER)
        val launcherPackages = pm.queryIntentActivities(launcherIntent, 0)
            .mapTo(HashSet()) { it.activityInfo.packageName }

        val installedApps = pm.getInstalledApplications(0)
        val out = mutableListOf<AppSizeEntry>()

        // Parallel snapshot arrays for the opt-in Rust diagnostic. Kotlin still
        // owns PackageManager and StorageStatsManager access and publishes results.
        val diagnosticPackageNames = Array(installedApps.size) { "" }
        val diagnosticLabels = Array(installedApps.size) { "" }
        val diagnosticFlags = IntArray(installedApps.size)
        val diagnosticHasLauncher = IntArray(installedApps.size)
        // AppSizeScanner currently includes this app itself; preserve that behavior.
        val diagnosticIsSelf = IntArray(installedApps.size)
        val diagnosticStatsAvailable = IntArray(installedApps.size)
        val diagnosticAppBytes = LongArray(installedApps.size)
        val diagnosticDataBytes = LongArray(installedApps.size)
        val diagnosticCacheBytes = LongArray(installedApps.size)
        var rustComparable = true

        for ((index, app) in installedApps.withIndex()) {
            diagnosticPackageNames[index] = app.packageName
            diagnosticLabels[index] = app.packageName
            diagnosticFlags[index] = app.flags
            diagnosticHasLauncher[index] = if (app.packageName in launcherPackages) 1 else 0

            try {
                val stats = statsManager.queryStatsForUid(uuid, app.uid)
                val appBytes = stats.appBytes
                val dataBytes = stats.dataBytes
                val cacheBytes = stats.cacheBytes
                val total = appBytes + dataBytes + cacheBytes
                if (appBytes < 0L || dataBytes < 0L || cacheBytes < 0L) {
                    rustComparable = false
                } else {
                    try {
                        Math.addExact(Math.addExact(appBytes, dataBytes), cacheBytes)
                    } catch (_: ArithmeticException) {
                        rustComparable = false
                    }
                }

                diagnosticStatsAvailable[index] = 1
                diagnosticAppBytes[index] = appBytes
                diagnosticDataBytes[index] = dataBytes
                diagnosticCacheBytes[index] = cacheBytes
                if (total <= 0L) continue

                val label = pm.getApplicationLabel(app).toString()
                diagnosticLabels[index] = label
                out += AppSizeEntry(
                    packageName = app.packageName,
                    label = label,
                    totalBytes = total,
                    appBytes = appBytes,
                    dataBytes = dataBytes,
                    cacheBytes = cacheBytes,
                    isUserApp = isUserApp(app, launcherPackages)
                )
            } catch (_: Exception) {
                // Skip apps we can't query — OEM restriction or mid-uninstall.
                diagnosticStatsAvailable[index] = 0
            }
        }

        val sorted = out.sortedByDescending { it.totalBytes }
        if (BuildConfig.RUST_ANDROID_ENABLED && rustComparable) {
            val native = RustNativeBridge.buildAppInventory(
                packageNames = diagnosticPackageNames,
                labels = diagnosticLabels,
                flags = diagnosticFlags,
                hasLauncher = diagnosticHasLauncher,
                isSelf = diagnosticIsSelf,
                statsAvailable = diagnosticStatsAvailable,
                appBytes = diagnosticAppBytes,
                dataBytes = diagnosticDataBytes,
                cacheBytes = diagnosticCacheBytes,
            )
            val matches = native != null &&
                native[0].toInt() == sorted.size &&
                sorted.indices.all { row ->
                    val offset = 1 + row * 6
                    val originalIndex = native[offset].toInt()
                    originalIndex in installedApps.indices &&
                        diagnosticPackageNames[originalIndex] == sorted[row].packageName &&
                        native[offset + 1] == sorted[row].totalBytes &&
                        native[offset + 2] == sorted[row].appBytes &&
                        native[offset + 3] == sorted[row].dataBytes &&
                        native[offset + 4] == sorted[row].cacheBytes &&
                        (native[offset + 5] == 1L) == sorted[row].isUserApp
                }
            android.util.Log.i(
                "RustNativeBridge",
                if (matches) {
                    "App inventory parity PASSED: installed=${installedApps.size}, entries=${sorted.size}"
                } else {
                    "App inventory parity FAILED: installed=${installedApps.size}, kotlinEntries=${sorted.size}, " +
                        "nativeEntries=${native?.firstOrNull() ?: -1L}"
                }
            )
        } else if (BuildConfig.RUST_ANDROID_ENABLED) {
            android.util.Log.w(
                "RustNativeBridge",
                "App inventory parity skipped: negative or overflowing StorageStats values"
            )
        }

        return sorted.also {
            cached = it
            cachedAtMs = android.os.SystemClock.elapsedRealtime()
        }
    }

    fun invalidate() {
        cached = null
        cachedAtMs = 0L
    }

    /**
     * Convenience overload used by callers that only have the package
     * name. Re-queries the PackageManager to make the same decision.
     */
    fun isUserApp(context: Context, packageName: String): Boolean {
        return try {
            val pm = context.packageManager
            val info = pm.getApplicationInfo(packageName, 0)
            val launcherIntent = Intent(Intent.ACTION_MAIN)
                .addCategory(Intent.CATEGORY_LAUNCHER)
                .setPackage(packageName)
            pm.queryIntentActivities(launcherIntent, 0).isNotEmpty() &&
                !((info.flags and ApplicationInfo.FLAG_SYSTEM) != 0 &&
                    (info.flags and ApplicationInfo.FLAG_UPDATED_SYSTEM_APP) == 0)
        } catch (_: Exception) {
            false
        }
    }

    private fun isUserApp(
        info: ApplicationInfo,
        launcherPackages: Set<String>
    ): Boolean {
        val isSystemOnly = (info.flags and ApplicationInfo.FLAG_SYSTEM) != 0 &&
            (info.flags and ApplicationInfo.FLAG_UPDATED_SYSTEM_APP) == 0
        return !isSystemOnly && info.packageName in launcherPackages
    }
}
