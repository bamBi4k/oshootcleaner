package io.github.bambi4k.oshootcleaner

import android.content.Context
import android.os.BatteryManager

/**
 * Result of the battery-time estimation. Only one of the two modes is
 * ever active at a time:
 *
 *   - [estimateAvailable] == true: shows an estimate of how long until
 *     the battery runs out (or is full). Derived from a live fuel gauge
 *     reading, averaged over a short rolling window.
 *   - [estimateAvailable] == false: shows how long ago the phone was last
 *     at 100%. Fallback for devices without a working fuel gauge.
 */
data class BatteryTimeEstimate(
    val estimateAvailable: Boolean,
    val minutesRemaining: Int,
    val isCharging: Boolean,
    val minutesToFull: Int,
    val lastFullChargeMs: Long,
    val batteryPercent: Int
) {
    val fractionForBar: Float
        get() = (batteryPercent.coerceIn(0, 100)) / 100f

    fun primaryLabel(context: Context): String {
        if (estimateAvailable) {
            val minutes = if (isCharging) minutesToFull else minutesRemaining
            return "≈ " + formatMinutes(minutes) + " " + context.getString(
                if (isCharging) R.string.battery_time_to_full
                else R.string.battery_time_to_empty
            )
        }
        if (lastFullChargeMs > 0L) {
            return formatLastFullCharge(context, lastFullChargeMs)
        }
        return context.getString(R.string.battery_time_na)
    }

    fun secondaryLabel(context: Context): String {
        return if (estimateAvailable) {
            context.getString(R.string.battery_time_live_hint)
        } else if (lastFullChargeMs > 0L) {
            context.getString(R.string.battery_time_last_full_subtitle)
        } else {
            context.getString(R.string.battery_time_last_full_unavailable)
        }
    }
}

private fun formatMinutes(min: Int): String {
    if (min <= 0) return "—"
    val h = min / 60
    val m = min % 60
    return when {
        h <= 0 -> "${m}m"
        m == 0 -> "${h}h"
        else -> "${h}h ${m}m"
    }
}

private fun formatLastFullCharge(context: Context, ts: Long): String {
    val delta = System.currentTimeMillis() - ts
    val min = delta / 60_000
    val hr = min / 60
    val day = hr / 24
    val ago = context.getString(R.string.battery_time_ago)
    return when {
        day >= 2 -> "$day d $ago"
        day >= 1 -> "1 d $ago"
        hr >= 1 -> "$hr h $ago"
        min >= 1 -> "$min min $ago"
        else -> context.getString(R.string.battery_time_just_now)
    }
}

object BatteryTimeEstimator {
    private val percentageTrendEstimator = BatteryPercentageTrendEstimator()
    @Volatile private var trendHistoryRestored = false

    /**
     * Time-weighted moving average of recent CURRENT_NOW readings.
     * Samples older than SMOOTHING_WINDOW_MS are dropped on each compute().
     * The newest sample gets weight 1.0, the oldest gets weight ~0.05.
     */
    private const val SMOOTHING_WINDOW_MS = 30_000L

    private data class Sample(val ua: Long, val atMs: Long)
    private val samples = ArrayDeque<Sample>()

    @Volatile private var lastCounterSampleMs: Long = 0L
    @Volatile private var lastCounterUah: Long = 0L

    /**
     * Returns a conservative time estimate. Real estimate only when the
     * device's fuel gauge is genuinely usable:
     *   1. CHARGE_COUNTER implies a plausible design capacity (2-8 Ah).
     *   2. CURRENT_NOW is in a plausible range (50 mA to 15 A).
     *   3. The counter has moved between the two most recent samples
     *      (i.e., it's not frozen).
     */
    fun compute(context: Context): BatteryTimeEstimate {
        val bm = context.getSystemService(Context.BATTERY_SERVICE) as BatteryManager

        val percent = bm.getIntProperty(BatteryManager.BATTERY_PROPERTY_CAPACITY)
            .coerceIn(0, 100)

        val status = bm.getIntProperty(BatteryManager.BATTERY_PROPERTY_STATUS)
        val charging = status == BatteryManager.BATTERY_STATUS_CHARGING ||
                status == BatteryManager.BATTERY_STATUS_FULL

        val chargeCounterUah = bm.getLongProperty(
            BatteryManager.BATTERY_PROPERTY_CHARGE_COUNTER
        )
        val currentNowUa = bm.getIntProperty(BatteryManager.BATTERY_PROPERTY_CURRENT_NOW)

        val lastFull = LastFullChargeStore.lastFullMs(context)

        // Check 1: counter implies a plausible design capacity (2-8 Ah)
        val inferredFullUah: Long? = if (chargeCounterUah > 0 && percent > 0) {
            val full = chargeCounterUah * 100L / percent
            if (full in 2_000_000L..8_000_000L) full else null
        } else null

        // Check 2: current in physically plausible range
        val absCurrentUa = kotlin.math.abs(currentNowUa.toLong())
        val currentSane = currentNowUa != Int.MIN_VALUE &&
                absCurrentUa in 50_000L..15_000_000L

        // Check 3: counter must be moving (not frozen)
        val now = System.currentTimeMillis()
        val counterMoving = isCounterMoving(chargeCounterUah, now)

        val estimable = inferredFullUah != null && currentSane && counterMoving

        // Collect and persist percentage history in every build. Rust remains
        // an opt-in parity diagnostic until its estimator is promoted.
        if (!trendHistoryRestored) {
            val restored = BatteryTrendHistoryStore.load(context, now)
            percentageTrendEstimator.restore(restored)
            if (BuildConfig.RUST_ANDROID_ENABLED) {
                restored.forEach { observation ->
                    RustNativeBridge.estimateBatteryTrend(
                        observation.percent,
                        observation.isCharging,
                        observation.timestampMs,
                    )
                }
            }
            trendHistoryRestored = true
        }
        val trend = percentageTrendEstimator.compute(percent, charging, now)
        android.util.Log.i(
            "BatteryTrend",
            "Observation diagnostics: percent=${trend.batteryPercent}, " +
                "range=${trend.minimumPercent}..${trend.maximumPercent}, " +
                "netDelta=${trend.maximumPercent - trend.minimumPercent}, " +
                "charging=${charging}, samples=${trend.sampleCount}, spanMs=${trend.spanMs}, " +
                "changedPairs=${trend.changedPairs}, directionalPairs=${trend.directionalPairs}, " +
                "qualifyingRates=${trend.qualifyingRates}"
        )
        BatteryTrendHistoryStore.save(
            context,
            percentageTrendEstimator.snapshot(charging),
        )

        // Keep diagnostics capability-oriented: Android vendors may expose only
        // a subset of fuel-gauge properties, and a rejected sensor must not be
        // mistaken for a broken battery or an application failure.
        if (BuildConfig.RUST_ANDROID_ENABLED) {
            val nativeTrend = try {
                RustNativeBridge.estimateBatteryTrend(percent, charging, now)
            } catch (error: Throwable) {
                android.util.Log.w(
                    "RustNativeBridge",
                    "Battery trend diagnostic unavailable: ${error.javaClass.simpleName}"
                )
                null
            }
            val expectedTrend = longArrayOf(
                if (trend.available) 1L else 0L,
                trend.minutes.toLong(),
                if (trend.isCharging) 1L else 0L,
                trend.confidencePermille.toLong(),
                trend.sampleCount.toLong(),
                trend.spanMs,
                trend.batteryPercent.toLong(),
            )
            android.util.Log.i(
                "RustNativeBridge",
                if (nativeTrend != null && nativeTrend.contentEquals(expectedTrend)) {
                    "Battery percentage trend parity PASSED: available=${trend.available}, " +
                        "samples=${trend.sampleCount}, spanMs=${trend.spanMs}, confidencePermille=${trend.confidencePermille}"
                } else {
                    "Battery percentage trend parity FAILED: kotlin=${expectedTrend.contentToString()}, " +
                        "native=${nativeTrend?.contentToString()}"
                }
            )
        }

        if (BuildConfig.RUST_ANDROID_ENABLED && lastFull >= 0L) {
            val capacityStatus = when {
                percent <= 0 -> "unavailable_percent"
                chargeCounterUah <= 0L -> "unavailable_charge_counter"
                inferredFullUah == null -> "implausible_inferred_capacity"
                else -> "valid"
            }
            val currentStatus = if (currentSane) "valid" else "unavailable_or_implausible"
            val counterStatus = if (counterMoving) "moving_or_not_yet_verified" else "unchanged_over_window"
            android.util.Log.i(
                "RustNativeBridge",
                "Battery estimator inputs: percent=$percent, chargeCounterUah=$chargeCounterUah, " +
                    "inferredFullCapacityUah=${inferredFullUah ?: -1L}, currentNowUa=$currentNowUa, " +
                    "capacityStatus=$capacityStatus, currentStatus=$currentStatus, counterStatus=$counterStatus"
            )
        }

        val result = if (!estimable) {
            BatteryTimeEstimate(
                estimateAvailable = false,
                minutesRemaining = 0,
                isCharging = charging,
                minutesToFull = 0,
                lastFullChargeMs = lastFull,
                batteryPercent = percent
            )
        } else {
            // ---- Time-weighted smoothing ----
            samples.addLast(Sample(absCurrentUa, now))
            while (samples.isNotEmpty() && now - samples.first().atMs > SMOOTHING_WINDOW_MS) {
                samples.removeFirst()
            }

            val smoothedCurrentUa = if (samples.isEmpty()) {
                absCurrentUa
            } else {
                var weightedSum = 0.0
                var weightTotal = 0.0
                val newestMs = samples.last().atMs
                samples.forEach { s ->
                    val ageMs = newestMs - s.atMs
                    val rawWeight = 1.0 - (ageMs.toDouble() / SMOOTHING_WINDOW_MS.toDouble())
                    val safeWeight = rawWeight.coerceAtLeast(0.05)
                    weightedSum += s.ua.toDouble() * safeWeight
                    weightTotal += safeWeight
                }
                if (weightTotal > 0.0) (weightedSum / weightTotal).toLong() else absCurrentUa
            }.coerceAtLeast(50_000L)

            val fullUah = inferredFullUah!!
            val minutesRemaining = (chargeCounterUah.toDouble() / smoothedCurrentUa.toDouble() * 60.0)
                .toInt()
                .coerceIn(0, 60 * 24 * 7)
            val toFullUah = (fullUah - chargeCounterUah).coerceAtLeast(0L)
            val minutesToFull = (toFullUah.toDouble() / smoothedCurrentUa.toDouble() * 60.0)
                .toInt()
                .coerceIn(0, 60 * 24)

            BatteryTimeEstimate(
                estimateAvailable = true,
                minutesRemaining = minutesRemaining,
                isCharging = charging,
                minutesToFull = minutesToFull,
                lastFullChargeMs = lastFull,
                batteryPercent = percent
            )
        }

        if (BuildConfig.RUST_ANDROID_ENABLED && lastFull >= 0L) {
            val native = try {
                RustNativeBridge.estimateBattery(
                    batteryPercent = percent,
                    chargeCounterUah = chargeCounterUah,
                    currentNowUa = currentNowUa,
                    isCharging = charging,
                    timestampMs = now,
                    lastFullChargeMs = lastFull,
                )
            } catch (error: Throwable) {
                android.util.Log.w(
                    "RustNativeBridge",
                    "Battery estimate diagnostic unavailable: ${error.javaClass.simpleName}"
                )
                null
            }
            val expected = longArrayOf(
                if (result.estimateAvailable) 1L else 0L,
                result.minutesRemaining.toLong(),
                if (result.isCharging) 1L else 0L,
                result.minutesToFull.toLong(),
                result.lastFullChargeMs,
                result.batteryPercent.toLong(),
            )
            android.util.Log.i(
                "RustNativeBridge",
                if (native != null && native.contentEquals(expected)) {
                    "Battery estimator parity PASSED: available=${result.estimateAvailable}, percent=${result.batteryPercent}"
                } else {
                    "Battery estimator parity FAILED: kotlin=${expected.contentToString()}, native=${native?.contentToString()}"
                }
            )
        }

        return result
    }

    /**
     * Compares the charge counter against a sample taken at least 3
     * seconds ago. If they differ, the counter is live. If they're
     * identical, we assume the fuel gauge is frozen.
     */
    private fun isCounterMoving(currentUah: Long, now: Long): Boolean {
        val prevMs = lastCounterSampleMs
        val prevUah = lastCounterUah
        lastCounterSampleMs = now
        lastCounterUah = currentUah
        if (prevMs == 0L) return true
        val elapsed = now - prevMs
        if (elapsed < 3_000L) return true
        return currentUah != prevUah
    }
}

/**
 * Percentage-only fallback for devices that do not expose reliable fuel-gauge
 * current or charge-counter values. This in-memory reference mirrors Rust.
 */
internal data class BatteryTrendObservation(
    val percent: Int,
    val isCharging: Boolean,
    val timestampMs: Long,
)

private object BatteryTrendHistoryStore {
    private const val PREFS = "oh_shoot_prefs"
    private const val KEY = "battery_trend_history_v1"
    private const val WINDOW_MS = 2L * 60L * 60L * 1_000L
    private const val MAX_SAMPLES = 256

    fun load(context: Context, nowMs: Long): List<BatteryTrendObservation> {
        val raw = context.getSharedPreferences(PREFS, Context.MODE_PRIVATE)
            .getString(KEY, null) ?: return emptyList()
        val parsed = raw.split(';').mapNotNull { record ->
            val fields = record.split(',')
            if (fields.size != 3) return@mapNotNull null
            val percent = fields[0].toIntOrNull() ?: return@mapNotNull null
            val charging = fields[1].toIntOrNull() ?: return@mapNotNull null
            val timestamp = fields[2].toLongOrNull() ?: return@mapNotNull null
            if (percent !in 0..100 || charging !in 0..1 || timestamp <= 0L) {
                return@mapNotNull null
            }
            BatteryTrendObservation(percent, charging == 1, timestamp)
        }.filter { it.timestampMs <= nowMs && nowMs - it.timestampMs <= WINDOW_MS }
            .takeLast(MAX_SAMPLES)

        if (parsed.size < 2 ||
            parsed.zipWithNext().any { (x, y) -> y.timestampMs <= x.timestampMs }
        ) return emptyList()
        return parsed
    }

    fun save(context: Context, observations: List<BatteryTrendObservation>) {
        val encoded = observations.takeLast(MAX_SAMPLES).joinToString(";") {
            "${it.percent},${if (it.isCharging) 1 else 0},${it.timestampMs}"
        }
        context.getSharedPreferences(PREFS, Context.MODE_PRIVATE)
            .edit().putString(KEY, encoded).apply()
    }
}

private class BatteryPercentageTrendEstimator {
    data class Estimate(
        val available: Boolean,
        val minutes: Int,
        val isCharging: Boolean,
        val confidencePermille: Int,
        val sampleCount: Int,
        val spanMs: Long,
        val batteryPercent: Int,
        val minimumPercent: Int,
        val maximumPercent: Int,
        val changedPairs: Int,
        val directionalPairs: Int,
        val qualifyingRates: Int,
    )

    private data class Sample(val percent: Int, val atMs: Long)
    private val samples = ArrayDeque<Sample>()
    fun restore(observations: List<BatteryTrendObservation>) {
        samples.clear()
        observations.takeLast(MAX_SAMPLES).forEach {
            samples.addLast(Sample(it.percent, it.timestampMs))
        }
    }

    fun snapshot(isCharging: Boolean): List<BatteryTrendObservation> =
        samples.map { BatteryTrendObservation(it.percent, isCharging, it.atMs) }

    fun compute(batteryPercent: Int, isCharging: Boolean, timestampMs: Long): Estimate {
        val percent = batteryPercent.coerceIn(0, 100)
        // External power state is metadata, not a proxy for net battery direction.
        // Preserve observations across USB/AC connection transitions.
        if (samples.lastOrNull()?.let { timestampMs <= it.atMs } == true) {
            samples.clear()
        }
        val shouldSample = samples.lastOrNull()?.let {
            timestampMs - it.atMs >= MIN_SAMPLE_INTERVAL_MS
        } ?: true
        if (shouldSample) samples.addLast(Sample(percent, timestampMs))
        while (samples.firstOrNull()?.let {
                timestampMs - it.atMs > TREND_WINDOW_MS
            } == true
        ) samples.removeFirst()
        while (samples.size > MAX_SAMPLES) samples.removeFirst()

        val spanMs = if (samples.size >= 2) {
            samples.last().atMs - samples.first().atMs
        } else 0L
        val increasingRates = mutableListOf<Double>()
        val decreasingRates = mutableListOf<Double>()
        var changedPairs = 0
        for (left in 0 until samples.size) {
            for (right in left + 1 until samples.size) {
                val a = samples.elementAt(left)
                val b = samples.elementAt(right)
                val elapsed = b.atMs - a.atMs
                if (elapsed < MIN_PAIR_SPAN_MS) continue
                val delta = b.percent - a.percent
                if (delta == 0) continue
                changedPairs++
                val magnitude = kotlin.math.abs(delta)
                if (magnitude >= MIN_DIRECTIONAL_DELTA_PERCENT) {
                    val rate = magnitude.toDouble() * 3_600_000.0 / elapsed.toDouble()
                    if (delta > 0) increasingRates += rate else decreasingRates += rate
                }
            }
        }

        val increasingPairs = (0 until samples.size).sumOf { left ->
            (left + 1 until samples.size).count { right ->
                val a = samples.elementAt(left)
                val b = samples.elementAt(right)
                b.atMs - a.atMs >= MIN_PAIR_SPAN_MS && b.percent > a.percent
            }
        }
        val decreasingPairs = changedPairs - increasingPairs
        val increasing = increasingPairs > decreasingPairs
        val directionalPairs = maxOf(increasingPairs, decreasingPairs)
        val rates = if (increasing) increasingRates else decreasingRates

        fun base(
            available: Boolean,
            minutes: Int = 0,
            confidence: Int = 0,
        ): Estimate = Estimate(
            available = available,
            minutes = minutes,
            isCharging = isCharging,
            confidencePermille = confidence,
            sampleCount = samples.size,
            spanMs = spanMs,
            batteryPercent = percent,
            minimumPercent = samples.minOfOrNull { it.percent } ?: percent,
            maximumPercent = samples.maxOfOrNull { it.percent } ?: percent,
            changedPairs = changedPairs,
            directionalPairs = directionalPairs,
            qualifyingRates = rates.size,
        )
        if (samples.size < 3 || spanMs < MIN_SPAN_MS || rates.isEmpty()) return base(false)
        val consistency = if (changedPairs == 0) 0.0
            else directionalPairs.toDouble() / changedPairs.toDouble()
        if (consistency < 0.75) return base(false)

        rates.sort()
        val middle = rates.size / 2
        val rate = if (rates.size % 2 == 0) {
            (rates[middle - 1] + rates[middle]) / 2.0
        } else rates[middle]
        if (!rate.isFinite() || rate <= 0.0) return base(false)

        val remainingPercent = if (increasing) 100 - percent else percent
        val minutes = (remainingPercent.toDouble() * 60.0 / rate)
            .let { kotlin.math.round(it).toInt().coerceIn(0, 10_080) }
        val sampleFactor = (samples.size.toDouble() / 8.0).coerceAtMost(1.0)
        val spanFactor = (spanMs.toDouble() / (60.0 * 60.0 * 1_000.0)).coerceAtMost(1.0)
        val confidence = (sampleFactor * spanFactor * consistency * 1_000.0)
            .let { kotlin.math.round(it).toInt().coerceIn(0, 1_000) }
        return base(true, minutes, confidence)
    }

    private companion object {
        const val TREND_WINDOW_MS = 2L * 60L * 60L * 1_000L
        const val MIN_SPAN_MS = 10L * 60L * 1_000L
        const val MIN_PAIR_SPAN_MS = 5L * 60L * 1_000L
        const val MIN_SAMPLE_INTERVAL_MS = 60L * 1_000L
        const val MIN_DIRECTIONAL_DELTA_PERCENT = 2
        const val MAX_SAMPLES = 256
    }
}
