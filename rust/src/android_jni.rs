//! Minimal JNI exports for validating the Android native-library build.
//!
//! Keep this module isolated from the platform-independent processing core.
//! JNI entry points must remain small and must never allow Rust panics to cross
//! the FFI boundary.

use core::ffi::c_void;

/// Version of the Kotlin/Rust bridge contract.
///
/// Increment this when a JNI signature or its externally visible semantics
/// change incompatibly.
pub const JNI_BRIDGE_VERSION: i32 = 1;

/// Returns the bridge contract version.
///
/// Kotlin declaration:
/// `external fun nativeBridgeVersion(): Int`
#[no_mangle]
pub extern "system" fn Java_io_github_bambi4k_oshootcleaner_RustNativeBridge_nativeBridgeVersion(
    _env: *mut c_void,
    _receiver: *mut c_void,
) -> i32 {
    JNI_BRIDGE_VERSION
}
