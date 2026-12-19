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

        val out = mutableListOf<AppSizeEntry>()
        for (app in pm.getInstalledApplications(0)) {
            try {
                val stats = statsManager.queryStatsForUid(uuid, app.uid)
                val total = stats.appBytes + stats.dataBytes + stats.cacheBytes
                if (total <= 0) continue

                out += AppSizeEntry(
                    packageName = app.packageName,
                    label = pm.getApplicationLabel(app).toString(),
                    totalBytes = total,
                    appBytes = stats.appBytes,
                    dataBytes = stats.dataBytes,
                    cacheBytes = stats.cacheBytes,
                    isUserApp = isUserApp(app, launcherPackages)
                )
            } catch (_: Exception) {
                // Skip apps we can't query — OEM restriction or mid-uninstall.
            }
        }
        return out.sortedByDescending { it.totalBytes }.also {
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
