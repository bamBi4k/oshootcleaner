package io.github.bambi4k.oshootcleaner

import android.content.Context

object StorageCache {
    private const val TTL_MS = 60_000L

    @Volatile private var cached: StorageBreakdown? = null
    @Volatile private var timestamp: Long = 0L

    @Synchronized
    fun get(context: Context): StorageBreakdown {
        val now = android.os.SystemClock.elapsedRealtime()
        val hit = cached
        if (hit != null && now - timestamp < TTL_MS) return hit

        val fresh = StorageBreakdownManager.compute(context)
        cached = fresh
        timestamp = now
        return fresh
    }

    @Synchronized
    fun invalidate() {
        cached = null
        timestamp = 0L
    }
}