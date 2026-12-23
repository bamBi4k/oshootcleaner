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

    private data class UsageStatsAcquisition(
        val lastUsed: Map<String, Long>,
        val failedItems: Long = 0L,
    )

    /**
     * Legacy result adapter. Analysis uses findUnusedAcquisition so failures
     * cannot be silently represented as a successful empty result.
     */
    fun findUnused(context: Context, thresholdDays: Int = 60): UnusedAppsResult =
        findUnusedAcquisition(context, thresholdDays).data
            ?: UnusedAppsResult(emptyList(), insufficientHistory = false, daysOfHistoryAvailable = 365)

    fun findUnusedAcquisition(
        context: Context,
        thresholdDays: Int = 60,
    ): AnalysisAcquisition<UnusedAppsResult> {
        fun unavailable(status: AnalysisSectionStatus): AnalysisAcquisition<UnusedAppsResult> {
            android.util.Log.i(
                "RustNativeBridge",
                "Unused-app acquisition: status=$status, entries=0, failedItems=0"
            )
            return when (status) {
                AnalysisSectionStatus.PERMISSION_DENIED -> AnalysisAcquisition.permissionDenied()
                else -> AnalysisAcquisition.failed()
            }
        }

        val usageAccess = try {
            hasUsageAccess(context)
        } catch (error: SecurityException) {
            android.util.Log.w("UnusedAppsFinder", "Usage access check denied", error)
            return unavailable(AnalysisSectionStatus.PERMISSION_DENIED)
        } catch (error: Exception) {
            android.util.Log.w("UnusedAppsFinder", "Usage access check failed", error)
            return unavailable(AnalysisSectionStatus.FAILED)
        }
        if (!usageAccess) return unavailable(AnalysisSectionStatus.PERMISSION_DENIED)

        val usm = try {
            context.getSystemService(Context.USAGE_STATS_SERVICE) as? UsageStatsManager
                ?: return unavailable(AnalysisSectionStatus.FAILED)
        } catch (error: Exception) {
            android.util.Log.w("UnusedAppsFinder", "Usage Stats service unavailable", error)
            return unavailable(AnalysisSectionStatus.FAILED)
        }
        val pm = try {
            context.packageManager
        } catch (error: Exception) {
            android.util.Log.w("UnusedAppsFinder", "PackageManager unavailable", error)
            return unavailable(AnalysisSectionStatus.FAILED)
        }

        val now = System.currentTimeMillis()
        val cutoff = now - thresholdDays.toLong() * 24 * 60 * 60 * 1000

        // Yearly aggregate remains the sole source of last-used timestamps.
        val usage = try {
            readYearlyLastUsed(usm, now) ?: return unavailable(AnalysisSectionStatus.FAILED)
        } catch (error: SecurityException) {
            android.util.Log.w("UnusedAppsFinder", "Yearly Usage Stats query denied", error)
            return unavailable(AnalysisSectionStatus.PERMISSION_DENIED)
        } catch (error: Exception) {
            android.util.Log.w("UnusedAppsFinder", "Yearly Usage Stats query failed", error)
            return unavailable(AnalysisSectionStatus.FAILED)
        }

        val installed = try {
            pm.getInstalledApplications(0)
                ?: return unavailable(AnalysisSectionStatus.FAILED)
        } catch (error: SecurityException) {
            android.util.Log.w("UnusedAppsFinder", "Installed-app enumeration denied", error)
            return unavailable(AnalysisSectionStatus.PERMISSION_DENIED)
        } catch (error: Exception) {
            android.util.Log.w("UnusedAppsFinder", "Installed-app enumeration failed", error)
            return unavailable(AnalysisSectionStatus.FAILED)
        }

        val out = mutableListOf<UnusedApp>()
        var failedItems = usage.failedItems
        val runRustDiagnostic = BuildConfig.RUST_ANDROID_ENABLED
        val diagnosticPackageNames = if (runRustDiagnostic) ArrayList<String>(installed.size) else null
        val diagnosticFlags = if (runRustDiagnostic) ArrayList<Int>(installed.size) else null
        val diagnosticHasLauncher = if (runRustDiagnostic) ArrayList<Int>(installed.size) else null
        val diagnosticIsSelf = if (runRustDiagnostic) ArrayList<Int>(installed.size) else null
        val diagnosticLastUsed = if (runRustDiagnostic) ArrayList<Long>(installed.size) else null

        for (app in installed) {
            val pkg = try {
                app.packageName
            } catch (error: Exception) {
                failedItems++
                continue
            }
            val isSelf = pkg == context.packageName
            val isSystemOnly =
                (app.flags and ApplicationInfo.FLAG_SYSTEM) != 0 &&
                    (app.flags and ApplicationInfo.FLAG_UPDATED_SYSTEM_APP) == 0

            // Preserve the original behavior: skip launcher queries for self
            // and system-only packages. A failed launcher query is not "no icon".
            val hasLauncher = if (isSelf || isSystemOnly) false else hasLauncherIcon(pm, pkg)
            if (hasLauncher == null) failedItems++
            val launcherAvailable = hasLauncher == true
            val timestamp = usage.lastUsed[pkg] ?: -1L

            if (runRustDiagnostic) {
                diagnosticPackageNames!!.add(pkg)
                diagnosticFlags!!.add(app.flags)
                diagnosticHasLauncher!!.add(if (launcherAvailable) 1 else 0)
                diagnosticIsSelf!!.add(if (isSelf) 1 else 0)
                diagnosticLastUsed!!.add(timestamp)
            }

            if (isSelf || isSystemOnly || !launcherAvailable) continue

            val ts = usage.lastUsed[pkg] ?: continue
            if (ts < MIN_VALID_MS || ts > now + 60_000L) continue
            if (ts >= cutoff) continue

            val label = try {
                pm.getApplicationLabel(app).toString()
            } catch (error: Exception) {
                failedItems++
                continue
            }
            out += UnusedApp(packageName = pkg, label = label, lastUsedMs = ts)
        }

        val sorted = out.sortedBy { it.lastUsedMs }

        // Kotlin independently builds the expected result. Rust's selected
        // original indices are consumed only after exact parity validation.
        var rustSorted: List<UnusedApp>? = null
        if (runRustDiagnostic && thresholdDays >= 0 && failedItems == 0L) {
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

            if (matches && native != null) {
                val labelsByPackage = sorted.associate { it.packageName to it.label }
                rustSorted = List(native[0].toInt()) { row ->
                    val originalIndex = native[1 + row * 2].toInt()
                    val packageName = packageNames[originalIndex]
                    UnusedApp(
                        packageName = packageName,
                        label = labelsByPackage[packageName] ?: return@List sorted[row],
                        lastUsedMs = native[2 + row * 2],
                    )
                }
            }

            android.util.Log.i(
                "RustNativeBridge",
                if (matches) {
                    "Unused-app aggregation parity PASSED: installed=${installed.size}, " +
                        "entries=${sorted.size}, thresholdDays=$thresholdDays, consumed=1"
                } else {
                    "Unused-app aggregation parity FAILED: installed=${installed.size}, kotlinEntries=${sorted.size}, " +
                        "nativeEntries=${native?.getOrNull(0) ?: -1L}, consumed=0"
                }
            )
        } else if (runRustDiagnostic && thresholdDays < 0) {
            android.util.Log.w(
                "RustNativeBridge",
                "Unused-app parity skipped: negative inactivity threshold"
            )
        } else if (runRustDiagnostic && failedItems > 0L) {
            android.util.Log.i(
                "RustNativeBridge",
                "Unused-app parity skipped: acquisition failures=$failedItems"
            )
        }

        val result = UnusedAppsResult(
            apps = rustSorted ?: sorted,
            insufficientHistory = false,
            daysOfHistoryAvailable = 365
        )
        val acquisition = if (failedItems > 0L) {
            AnalysisAcquisition.partial(result, failedItems)
        } else {
            AnalysisAcquisition.complete(result)
        }
        return acquisition
    }

    /**
     * Reads lastTimeUsed from the yearly aggregate. Android may return null
     * when no usage data is available; that is a valid empty observation.
     * Provider exceptions remain acquisition failures.
     */
    private fun readYearlyLastUsed(
        usm: UsageStatsManager,
        now: Long,
    ): UsageStatsAcquisition? {
        val stats = try {
            usm.queryUsageStats(
                UsageStatsManager.INTERVAL_YEARLY,
                now - 365L * 24 * 60 * 60 * 1000,
                now
            ) ?: return UsageStatsAcquisition(emptyMap())
        } catch (error: SecurityException) {
            throw error
        } catch (error: Exception) {
            android.util.Log.w("UnusedAppsFinder", "Yearly Usage Stats query failed", error)
            return null
        }

        val result = mutableMapOf<String, Long>()
        var failedItems = 0L
        for (stat in stats) {
            try {
                val ts = stat.lastTimeUsed
                if (ts > 0L) {
                    val previous = result[stat.packageName] ?: 0L
                    if (ts > previous) result[stat.packageName] = ts
                }
            } catch (error: Exception) {
                failedItems++
            }
        }
        return UsageStatsAcquisition(result, failedItems)
    }

    private fun hasLauncherIcon(pm: PackageManager, pkg: String): Boolean? {
        val intent = Intent(Intent.ACTION_MAIN)
            .addCategory(Intent.CATEGORY_LAUNCHER)
            .setPackage(pkg)
        return try {
            pm.queryIntentActivities(intent, 0).isNotEmpty()
        } catch (error: Exception) {
            null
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
