package io.github.bambi4k.oshootcleaner

/**
 * Minimal entry point for the Rust shared library.
 *
 * This object is intentionally not called by production code yet. The native
 * build smoke test can use [isBridgeCompatible] after the library has been
 * packaged into the APK.
 */
internal object RustNativeBridge {
    const val EXPECTED_BRIDGE_VERSION = 1

    init {
        System.loadLibrary("ohshootcleaner_core")
    }

    external fun nativeBridgeVersion(): Int

    fun isBridgeCompatible(): Boolean =
        nativeBridgeVersion() == EXPECTED_BRIDGE_VERSION
}
