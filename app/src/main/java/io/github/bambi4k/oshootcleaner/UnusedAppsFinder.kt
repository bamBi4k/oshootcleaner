package io.github.bambi4k.oshootcleaner

import android.app.AppOpsManager
import android.app.usage.UsageStatsManager
import android.content.Context
import android.content.Intent
import android.content.pm.ApplicationInfo
import android.content.pm.PackageManager
import android.os.Process

object UnusedAppsFinder {

    /**
     * Timestamps before 2010 are placeholder values written by OEM ROMs.
     */
    private const val MIN_VALID_MS = 1_262_304_000_000L

    /**
     * The yearly bucket is the most reliable source of "when was this app
     * last opened by the user." Android Settings uses the same source.
     *
     * It survives for as long as the app is installed. The event stream is
     * contaminated by system-initiated resumes (media resumption, share
     * sheets, edge lighting), so we do NOT let it override the yearly value
     * when the yearly value is significantly older.
     */
    fun findUnused(
        context: Context,
        thresholdDays: Int = 60
    ): UnusedAppsResult {
        val usm = context.getSystemService(Context.USAGE_STATS_SERVICE) as UsageStatsManager
        val pm = context.packageManager
        val now = System.currentTimeMillis()
        val cutoff = now - thresholdDays.toLong() * 24 * 60 * 60 * 1000

        // Single source of truth: yearly usage stats.
        val lastUsed = readYearlyLastUsed(usm, now)

        val installed = try {
            pm.getInstalledApplications(0)
        } catch (_: Exception) {
            emptyList()
        }

        val out = mutableListOf<UnusedApp>()
        val runRustDiagnostic = BuildConfig.RUST_ANDROID_ENABLED
        val diagnosticPackageNames = if (runRustDiagnostic) ArrayList<String>(installed.size) else null
        val diagnosticFlags = if (runRustDiagnostic) ArrayList<Int>(installed.size) else null
        val diagnosticHasLauncher = if (runRustDiagnostic) ArrayList<Int>(installed.size) else null
        val diagnosticIsSelf = if (runRustDiagnostic) ArrayList<Int>(installed.size) else null
        val diagnosticLastUsed = if (runRustDiagnostic) ArrayList<Long>(installed.size) else null

        for (app in installed) {
            val pkg = app.packageName
            val isSelf = pkg == context.packageName
            val isSystemOnly =
                (app.flags and ApplicationInfo.FLAG_SYSTEM) != 0 &&
                    (app.flags and ApplicationInfo.FLAG_UPDATED_SYSTEM_APP) == 0

            // Preserve the original Android query behavior: launcher checks are
            // skipped for the host app and system-only packages.
            val hasLauncher = !isSelf && !isSystemOnly && hasLauncherIcon(pm, pkg)
            val timestamp = lastUsed[pkg] ?: -1L

            if (runRustDiagnostic) {
                diagnosticPackageNames!!.add(pkg)
                diagnosticFlags!!.add(app.flags)
                diagnosticHasLauncher!!.add(if (hasLauncher) 1 else 0)
                diagnosticIsSelf!!.add(if (isSelf) 1 else 0)
                diagnosticLastUsed!!.add(timestamp)
            }

            if (isSelf || isSystemOnly || !hasLauncher) continue

            val ts = lastUsed[pkg] ?: continue
            if (ts < MIN_VALID_MS || ts > now + 60_000L) continue
            if (ts >= cutoff) continue

            out += UnusedApp(
                packageName = pkg,
                label = pm.getApplicationLabel(app).toString(),
                lastUsedMs = ts
            )
        }

        val sorted = out.sortedBy { it.lastUsedMs }

        // Diagnostic only: Kotlin retains the published result. Rust receives
        // the exact PackageManager/UsageStats snapshot used by this loop.
        if (runRustDiagnostic && thresholdDays >= 0) {
            val packageNames = diagnosticPackageNames!!.toTypedArray()
            val flags = diagnosticFlags!!.toIntArray()
            val hasLauncher = diagnosticHasLauncher!!.toIntArray()
            val isSelf = diagnosticIsSelf!!.toIntArray()
            val timestamps = diagnosticLastUsed!!.toLongArray()
            val native = try {
                RustNativeBridge.findUnusedApps(
                    packageNames = packageNames,
                    flags = flags,
                    hasLauncher = hasLauncher,
                    isSelf = isSelf,
                    lastUsedMs = timestamps,
                    nowMs = now,
                    thresholdDays = thresholdDays,
                )
            } catch (error: Throwable) {
                android.util.Log.w(
                    "RustNativeBridge",
                    "Unused-app diagnostic unavailable: ${error.javaClass.simpleName}"
                )
                null
            }

            val originalIndexByPackage = HashMap<String, Int>(packageNames.size)
            packageNames.forEachIndexed { index, packageName ->
                originalIndexByPackage[packageName] = index
            }
            val matches = native != null &&
                native[0] == sorted.size.toLong() &&
                sorted.indices.all { row ->
                    val app = sorted[row]
                    val expectedIndex = originalIndexByPackage[app.packageName]
                    expectedIndex != null &&
                        native[1 + row * 2] == expectedIndex.toLong() &&
                        native[2 + row * 2] == app.lastUsedMs
                }

            android.util.Log.i(
                "RustNativeBridge",
                if (matches) {
                    "Unused-app parity PASSED: installed=${installed.size}, entries=${sorted.size}, thresholdDays=$thresholdDays"
                } else {
                    "Unused-app parity FAILED: installed=${installed.size}, kotlinEntries=${sorted.size}, " +
                        "nativeEntries=${native?.getOrNull(0) ?: -1L}"
                }
            )
        } else if (runRustDiagnostic) {
            android.util.Log.w(
                "RustNativeBridge",
                "Unused-app parity skipped: negative inactivity threshold"
            )
        }

        return UnusedAppsResult(
            apps = sorted,
            insufficientHistory = false,
            daysOfHistoryAvailable = 365
        )
    }

    /**
     * Reads `lastTimeUsed` from the yearly aggregate for every package.
     * This is what Android Settings > Apps > Special access > Last used
     * reads, and it's the number users see and trust.
     */
    private fun readYearlyLastUsed(
        usm: UsageStatsManager,
        now: Long
    ): Map<String, Long> {
        val result = mutableMapOf<String, Long>()
        try {
            val stats = usm.queryUsageStats(
                UsageStatsManager.INTERVAL_YEARLY,
                now - 365L * 24 * 60 * 60 * 1000,
                now
            )
            stats?.forEach { s ->
                val ts = s.lastTimeUsed
                if (ts > 0L) {
                    // If we see the same package twice, keep the newest value.
                    val prev = result[s.packageName] ?: 0L
                    if (ts > prev) result[s.packageName] = ts
                }
            }
        } catch (_: Exception) { }
        return result
    }

    private fun hasLauncherIcon(pm: PackageManager, pkg: String): Boolean {
        val intent = Intent(Intent.ACTION_MAIN)
            .addCategory(Intent.CATEGORY_LAUNCHER)
            .setPackage(pkg)
        return try {
            pm.queryIntentActivities(intent, 0).isNotEmpty()
        } catch (_: Exception) {
            false
        }
    }

    fun hasUsageAccess(context: Context): Boolean {
        val appOps = context.getSystemService(Context.APP_OPS_SERVICE) as AppOpsManager
        val mode = appOps.unsafeCheckOpNoThrow(
            AppOpsManager.OPSTR_GET_USAGE_STATS,
            Process.myUid(),
            context.packageName
        )
        return mode == AppOpsManager.MODE_ALLOWED
    }
}
