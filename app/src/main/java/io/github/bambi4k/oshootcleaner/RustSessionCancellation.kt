package io.github.bambi4k.oshootcleaner

import android.util.Log
import kotlinx.coroutines.InternalCoroutinesApi
import kotlinx.coroutines.Job
import kotlinx.coroutines.DisposableHandle

/**
 * Connects coroutine cancellation to a live native scan session.
 *
 * The callback runs as soon as the Job enters its cancelling state, allowing
 * a synchronous JNI operation on another thread to observe native cancellation.
 */
@OptIn(InternalCoroutinesApi::class)
internal fun registerNativeSessionCancellation(
    job: Job?,
    handle: Long,
    onCancellationForwarded: ((Int) -> Unit)? = null,
): DisposableHandle? {
    if (job == null || handle <= 0L) return null

    return job.invokeOnCompletion(
        onCancelling = true,
        invokeImmediately = true,
    ) { cause ->
        if (cause != null) {
            val cancelStatus = try {
                RustNativeBridge.cancelSession(handle)
            } catch (_: Throwable) {
                RustNativeBridge.STATUS_INTERNAL_ERROR
            }
            onCancellationForwarded?.invoke(cancelStatus)
            Log.i(
                "RustNativeBridge",
                "Coroutine cancellation forwarded to native session: " +
                    "handle=$handle, status=$cancelStatus",
            )
        }
    }
}
