package io.github.bambi4k.oshootcleaner

/**
 * Immutable snapshot returned by the native session registry.
 *
 * The native array layout is:
 * [runId, status, stage, completedStages, totalStages,
 *  processedOperations, totalOperations].
 *
 * Status values: 1 running, 2 cancelling, 3 cancelled, 4 completed, 5 failed.
 * Stage values: 0 none, 1 large files, 2 downloads, 3 duplicate candidates,
 * 4 duplicate verification.
 */
internal data class RustNativeProgress(
    val runId: Long,
    val status: Int,
    val stage: Int,
    val completedStages: Long,
    val totalStages: Long,
    val processedOperations: Long,
    val totalOperations: Long,
)

/**
 * Native entry point for the Rust shared library.
 *
 * This wrapper is scaffolding for the opt-in Rust path. It does not change the
 * production Kotlin duplicate-scanning implementation.
 */
internal object RustNativeBridge {
    const val EXPECTED_BRIDGE_VERSION = 1

    const val STATUS_OK = 0
    const val STATUS_INVALID_ARGUMENT = 1
    const val STATUS_INVALID_HANDLE = 2
    const val STATUS_INVALID_STATE = 3
    const val STATUS_CANCELLED = 4
    const val STATUS_IO_FAILURE = 5
    const val STATUS_INTERNAL_ERROR = 6

    private const val PROGRESS_FIELD_COUNT = 7

    init {
        System.loadLibrary("ohshootcleaner_core")
    }

    external fun nativeBridgeVersion(): Int
    private external fun nativeCreateSession(): Long
    private external fun nativeCancelSession(handle: Long): Int
    private external fun nativeSessionProgress(handle: Long): LongArray?
    private external fun nativeDestroySession(handle: Long): Int

    fun isBridgeCompatible(): Boolean =
        nativeBridgeVersion() == EXPECTED_BRIDGE_VERSION

    /** Creates a native session, or returns zero if creation failed. */
    fun createSession(): Long = nativeCreateSession()

    /** Requests cooperative cancellation without invalidating the handle. */
    fun cancelSession(handle: Long): Int = nativeCancelSession(handle)

    /**
     * Reads one consistent progress snapshot.
     *
     * Returns null when the handle is invalid or JNI could not allocate the
     * result array. The caller must not interpret null as a completed scan.
     */
    fun sessionProgress(handle: Long): RustNativeProgress? {
        val values = nativeSessionProgress(handle) ?: return null
        if (values.size != PROGRESS_FIELD_COUNT) return null
        return RustNativeProgress(
            runId = values[0],
            status = values[1].toInt(),
            stage = values[2].toInt(),
            completedStages = values[3],
            totalStages = values[4],
            processedOperations = values[5],
            totalOperations = values[6],
        )
    }

    /** Removes the handle and requests cancellation of active work. */
    fun destroySession(handle: Long): Int = nativeDestroySession(handle)
}
