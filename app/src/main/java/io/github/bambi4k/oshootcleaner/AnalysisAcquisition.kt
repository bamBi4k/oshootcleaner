package io.github.bambi4k.oshootcleaner

/**
 * Availability and quality of one Android-backed Analysis section.
 *
 * The Android adapter owns acquisition. Rust receives this explicit outcome
 * alongside the acquired data so an empty successful result cannot be
 * confused with a denied or failed query.
 */
internal enum class AnalysisSectionStatus(val snapshotCode: Int) {
    NOT_RUN(0),
    COMPLETE(1),
    PARTIAL(2),
    PERMISSION_DENIED(3),
    UNSUPPORTED(4),
    FAILED(5),
}

/**
 * A section outcome. COMPLETE and PARTIAL always carry data (including an
 * empty collection); unavailable outcomes do not. PARTIAL requires at least
 * one failed item. FAILED may retain useful partial data.
 */
internal data class AnalysisAcquisition<out T>(
    val data: T?,
    val status: AnalysisSectionStatus,
    val failedItems: Long = 0L,
) {
    init {
        require(failedItems >= 0L)
        when (status) {
            AnalysisSectionStatus.NOT_RUN,
            AnalysisSectionStatus.PERMISSION_DENIED,
            AnalysisSectionStatus.UNSUPPORTED -> {
                require(data == null)
                require(failedItems == 0L)
            }
            AnalysisSectionStatus.COMPLETE -> {
                require(data != null)
                require(failedItems == 0L)
            }
            AnalysisSectionStatus.PARTIAL -> {
                require(data != null)
                require(failedItems > 0L)
            }
            AnalysisSectionStatus.FAILED -> Unit
        }
    }

    companion object {
        fun <T> notRun() = AnalysisAcquisition<T>(null, AnalysisSectionStatus.NOT_RUN)
        fun <T> complete(data: T) = AnalysisAcquisition(data, AnalysisSectionStatus.COMPLETE)
        fun <T> partial(data: T, failedItems: Long) =
            AnalysisAcquisition(data, AnalysisSectionStatus.PARTIAL, failedItems)
        fun <T> permissionDenied() =
            AnalysisAcquisition<T>(null, AnalysisSectionStatus.PERMISSION_DENIED)
        fun <T> unsupported() =
            AnalysisAcquisition<T>(null, AnalysisSectionStatus.UNSUPPORTED)
        fun <T> failed(data: T? = null, failedItems: Long = 0L) =
            AnalysisAcquisition(data, AnalysisSectionStatus.FAILED, failedItems)
    }
}
