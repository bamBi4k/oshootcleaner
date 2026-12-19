//! JNI exports for the Android native bridge.
//!
//! Keep JNI conversion and Android-specific code isolated from the
//! platform-independent processing core. No Rust pointers or enum layouts
//! cross this boundary.

use core::ffi::c_void;
use jni::sys::{jint, jlong, jlongArray as JLongArrayRaw, jobject, JNIEnv as JniNativeEnv};
use jni::JNIEnv;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::OnceLock;

use crate::jni_contract::{NativeProgressSnapshot, NativeStatusCode};
use crate::native_sessions::NativeSessionRegistry;

/// Version of the Kotlin/Rust bridge contract.
///
/// Additive lifecycle methods do not change the existing version-1 smoke-test
/// contract. Increment this only for an incompatible externally visible API
/// or semantic change.
pub const JNI_BRIDGE_VERSION: i32 = 1;

static SESSION_REGISTRY: OnceLock<NativeSessionRegistry> = OnceLock::new();

fn registry() -> &'static NativeSessionRegistry {
    SESSION_REGISTRY.get_or_init(NativeSessionRegistry::default)
}

fn status_code(result: Result<(), NativeStatusCode>) -> jint {
    result.map_or_else(|error| error as jint, |_| NativeStatusCode::Ok as jint)
}

fn as_jlong(value: u64) -> jlong {
    jlong::try_from(value).unwrap_or(jlong::MAX)
}

fn progress_values(progress: NativeProgressSnapshot) -> [jlong; 7] {
    [
        as_jlong(progress.run_id),
        progress.status as jlong,
        progress.stage as jlong,
        progress.completed_stages as jlong,
        progress.total_stages as jlong,
        as_jlong(progress.processed_operations),
        as_jlong(progress.total_operations),
    ]
}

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

/// Creates a native session and returns a non-zero opaque handle.
///
/// Returns zero if native session creation cannot complete.
#[no_mangle]
pub extern "system" fn Java_io_github_bambi4k_oshootcleaner_RustNativeBridge_nativeCreateSession(
    _env: *mut JniNativeEnv,
    _receiver: jobject,
) -> jlong {
    catch_unwind(|| as_jlong(registry().create_session())).unwrap_or(0)
}

/// Requests cooperative cancellation. The handle remains valid until destroy.
#[no_mangle]
pub extern "system" fn Java_io_github_bambi4k_oshootcleaner_RustNativeBridge_nativeCancelSession(
    _env: *mut JniNativeEnv,
    _receiver: jobject,
    handle: jlong,
) -> jint {
    if handle <= 0 {
        return NativeStatusCode::InvalidHandle as jint;
    }
    catch_unwind(AssertUnwindSafe(|| registry().cancel(handle as u64)))
        .map(status_code)
        .unwrap_or(NativeStatusCode::InternalError as jint)
}

/// Returns [runId, status, stage, completedStages, totalStages,
/// processedOperations, totalOperations], or null for an invalid handle.
#[no_mangle]
pub extern "system" fn Java_io_github_bambi4k_oshootcleaner_RustNativeBridge_nativeSessionProgress(
    raw_env: *mut JniNativeEnv,
    _receiver: jobject,
    handle: jlong,
) -> JLongArrayRaw {
    if handle <= 0 {
        return core::ptr::null_mut();
    }

    let result = catch_unwind(AssertUnwindSafe(|| registry().progress(handle as u64)));
    let Ok(Ok(progress)) = result else {
        return core::ptr::null_mut();
    };

    let values = progress_values(progress);
    let Ok(mut env) = (unsafe { JNIEnv::from_raw(raw_env) }) else {
        return core::ptr::null_mut();
    };
    let Ok(array) = env.new_long_array(values.len() as i32) else {
        return core::ptr::null_mut();
    };
    if env.set_long_array_region(&array, 0, &values).is_err() {
        return core::ptr::null_mut();
    }
    array.into_raw()
}

/// Removes the public handle and requests cancellation of active work.
#[no_mangle]
pub extern "system" fn Java_io_github_bambi4k_oshootcleaner_RustNativeBridge_nativeDestroySession(
    _env: *mut JniNativeEnv,
    _receiver: jobject,
    handle: jlong,
) -> jint {
    if handle <= 0 {
        return NativeStatusCode::InvalidHandle as jint;
    }
    catch_unwind(AssertUnwindSafe(|| registry().destroy(handle as u64)))
        .map(status_code)
        .unwrap_or(NativeStatusCode::InternalError as jint)
}
