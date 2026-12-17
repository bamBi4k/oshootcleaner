package io.github.bambi4k.oshootcleaner

import android.content.Context

data class DuplicateScope(
    val includeImages: Boolean,
    val includeVideos: Boolean,
    val includeAudio: Boolean,
    val includeDownloads: Boolean,
    val includeInternal: Boolean,
    val includeSdCard: Boolean,
    val minSizeBytes: Long
) {
    companion object {
        val DEFAULT = DuplicateScope(
            includeImages = true,
            includeVideos = true,
            includeAudio = true,
            includeDownloads = true,
            includeInternal = true,
            includeSdCard = true,
            minSizeBytes = 64L
        )

        private const val PREFS = "oh_shoot_prefs"
        private const val KEY_IMG = "dupe_img"
        private const val KEY_VID = "dupe_vid"
        private const val KEY_AUD = "dupe_aud"
        private const val KEY_DL = "dupe_dl"
        private const val KEY_INTERNAL = "dupe_internal"
        private const val KEY_SDCARD = "dupe_sdcard"
        private const val KEY_SIZE = "dupe_min_size"
        private const val KEY_CONFIG_VERSION = "dupe_scan_config_version"
        private const val CONFIG_VERSION = 7

        fun load(context: Context): DuplicateScope {
            val prefs = context.getSharedPreferences(PREFS, Context.MODE_PRIVATE)

            if (prefs.getInt(KEY_CONFIG_VERSION, 0) < CONFIG_VERSION) {
                prefs.edit()
                    .putBoolean(KEY_IMG, DEFAULT.includeImages)
                    .putBoolean(KEY_VID, DEFAULT.includeVideos)
                    .putBoolean(KEY_AUD, DEFAULT.includeAudio)
                    .putBoolean(KEY_DL, DEFAULT.includeDownloads)
                    .putBoolean(KEY_INTERNAL, DEFAULT.includeInternal)
                    .putBoolean(KEY_SDCARD, DEFAULT.includeSdCard)
                    .putLong(KEY_SIZE, DEFAULT.minSizeBytes)
                    .putInt(KEY_CONFIG_VERSION, CONFIG_VERSION)
                    .apply()
            }

            return DuplicateScope(
                includeImages = prefs.getBoolean(KEY_IMG, DEFAULT.includeImages),
                includeVideos = prefs.getBoolean(KEY_VID, DEFAULT.includeVideos),
                includeAudio = prefs.getBoolean(KEY_AUD, DEFAULT.includeAudio),
                includeDownloads = prefs.getBoolean(KEY_DL, DEFAULT.includeDownloads),
                includeInternal = prefs.getBoolean(KEY_INTERNAL, DEFAULT.includeInternal),
                includeSdCard = prefs.getBoolean(KEY_SDCARD, DEFAULT.includeSdCard),
                minSizeBytes = prefs.getLong(KEY_SIZE, DEFAULT.minSizeBytes).coerceAtLeast(64L)
            )
        }

        fun save(context: Context, scope: DuplicateScope) {
            context.getSharedPreferences(PREFS, Context.MODE_PRIVATE).edit()
                .putBoolean(KEY_IMG, scope.includeImages)
                .putBoolean(KEY_VID, scope.includeVideos)
                .putBoolean(KEY_AUD, scope.includeAudio)
                .putBoolean(KEY_DL, scope.includeDownloads)
                .putBoolean(KEY_INTERNAL, scope.includeInternal)
                .putBoolean(KEY_SDCARD, scope.includeSdCard)
                .putLong(KEY_SIZE, scope.minSizeBytes.coerceAtLeast(64L))
                .putInt(KEY_CONFIG_VERSION, CONFIG_VERSION)
                .apply()
        }
    }
}