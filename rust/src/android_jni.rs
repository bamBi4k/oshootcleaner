//! JNI exports for the Android native bridge.
//!
//! Keep JNI conversion and Android-specific code isolated from the
//! platform-independent processing core. No Rust pointers or enum layouts
//! cross this boundary.

use core::ffi::c_void;
#[cfg(target_os = "android")]
use std::ffi::CString;
#[cfg(target_os = "android")]
use std::os::raw::c_char;

#[cfg(target_os = "android")]
#[link(name = "log")]
extern "C" {
    fn __android_log_write(priority: i32, tag: *const c_char, text: *const c_char) -> i32;
}

#[cfg(target_os = "android")]
fn log_native_verification_detail(message: &str) {
    let Ok(tag) = CString::new("RustNativeBridge") else {
        return;
    };
    let sanitized = message.replace('\0', "�");
    let Ok(text) = CString::new(sanitized) else {
        return;
    };
    // ANDROID_LOG_WARN = 5. This is diagnostic-only and does not affect results.
    unsafe {
        __android_log_write(
            5,
            tag.as_ptr() as *const c_char,
            text.as_ptr() as *const c_char,
        );
    }
}

use jni::objects::{JObject, JObjectArray, JString, JValue};
use jni::sys::{
    jint, jlong, jlongArray as JLongArrayRaw, jobject, jobjectArray as JObjectArrayRaw, jstring,
    JNIEnv as JniNativeEnv,
};
use jni::JNIEnv;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::{Arc, Mutex, OnceLock};

use crate::duplicate_verification::{
    verify_candidate_files, DuplicateHashFailureKind, DuplicateHashStage,
};
use crate::duplicates::{build_candidate_groups, CandidateGroup, DuplicateInput};
use crate::hashing::content_fingerprint_cancellable;
use crate::jni_contract::{
    validate_request, NativeDuplicateScanRequest, NativeDuplicateScanResult, NativeFailureStage,
    NativeFileFailure, NativeFileMetadata, NativeProgressSnapshot, NativeStatusCode,
    NativeVerifiedGroup, DUPLICATE_SCAN_CONTRACT_VERSION,
};
use crate::native_sessions::NativeSessionRegistry;
use crate::owned_fd::{take_owned_file_descriptor, CancellableFile};
use crate::storage_scan::{
    filter_large_files, summarize_downloads, LargeFileScope, MediaCategory, MediaFileRecord,
    StorageVolume,
};

/// Version of the Kotlin/Rust bridge contract.
///
/// Additive lifecycle methods do not change the existing version-1 smoke-test
/// contract. Increment this only for an incompatible externally visible API
/// or semantic change.
pub const JNI_BRIDGE_VERSION: i32 = 1;

static SESSION_REGISTRY: OnceLock<NativeSessionRegistry> = OnceLock::new();
static BATTERY_ESTIMATOR: OnceLock<Mutex<crate::battery::BatteryEstimator>> = OnceLock::new();
static BATTERY_TREND_ESTIMATOR: OnceLock<Mutex<crate::battery_trend::BatteryTrendEstimator>> =
    OnceLock::new();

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
    let Ok(env) = (unsafe { JNIEnv::from_raw(raw_env) }) else {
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

fn read_string_array(env: &mut JNIEnv<'_>, raw_array: JObjectArrayRaw) -> Result<Vec<String>, ()> {
    if raw_array.is_null() {
        return Err(());
    }
    let array = unsafe { JObjectArray::from_raw(raw_array) };
    let length = env.get_array_length(&array).map_err(|_| ())?;
    let mut values = Vec::with_capacity(length as usize);
    for index in 0..length {
        let object = env
            .get_object_array_element(&array, index)
            .map_err(|_| ())?;
        if object.is_null() {
            return Err(());
        }
        let value = JString::from(object);
        let value = env.get_string(&value).map_err(|_| ())?;
        values.push(value.to_string_lossy().into_owned());
    }
    Ok(values)
}

fn read_long_array(
    env: &mut JNIEnv<'_>,
    raw_array: jni::sys::jlongArray,
) -> Result<Vec<jlong>, ()> {
    if raw_array.is_null() {
        return Err(());
    }
    let array = unsafe { jni::objects::JLongArray::from_raw(raw_array) };
    let length = env.get_array_length(&array).map_err(|_| ())?;
    let mut values = vec![0; length as usize];
    env.get_long_array_region(&array, 0, &mut values)
        .map_err(|_| ())?;
    Ok(values)
}

fn read_int_array(env: &mut JNIEnv<'_>, raw_array: jni::sys::jintArray) -> Result<Vec<jint>, ()> {
    if raw_array.is_null() {
        return Err(());
    }
    let array = unsafe { jni::objects::JIntArray::from_raw(raw_array) };
    let length = env.get_array_length(&array).map_err(|_| ())?;
    let mut values = vec![0; length as usize];
    env.get_int_array_region(&array, 0, &mut values)
        .map_err(|_| ())?;
    Ok(values)
}

fn candidate_result_values(groups: &[crate::duplicates::CandidateGroup]) -> Option<Vec<jlong>> {
    let group_count = jlong::try_from(groups.len()).ok()?;
    let mut values = Vec::new();
    values.push(group_count);
    for group in groups {
        values.push(jlong::try_from(group.size_bytes).ok()?);
        values.push(jlong::try_from(group.file_indices.len()).ok()?);
        for &index in &group.file_indices {
            values.push(jlong::try_from(index).ok()?);
        }
    }
    Some(values)
}

/// Builds candidate groups from Kotlin-filtered metadata.
///
/// The returned LongArray is encoded as:
/// [groupCount, sizeBytes, indexCount, index..., sizeBytes, indexCount, ...].
/// Every index refers to the original parallel-array position.
#[no_mangle]
pub extern "system" fn Java_io_github_bambi4k_oshootcleaner_RustNativeBridge_nativeBuildDuplicateCandidates(
    raw_env: *mut JniNativeEnv,
    _receiver: jobject,
    raw_canonical_keys: JObjectArrayRaw,
    raw_display_names: JObjectArrayRaw,
    raw_locations: JObjectArrayRaw,
    raw_sizes: jni::sys::jlongArray,
    raw_modified_times: jni::sys::jlongArray,
    minimum_size_bytes: jlong,
) -> JLongArrayRaw {
    if raw_env.is_null()
        || raw_canonical_keys.is_null()
        || raw_display_names.is_null()
        || raw_locations.is_null()
        || raw_sizes.is_null()
        || raw_modified_times.is_null()
        || minimum_size_bytes < 0
    {
        return core::ptr::null_mut();
    }

    let result = catch_unwind(AssertUnwindSafe(|| {
        let mut env = unsafe { JNIEnv::from_raw(raw_env) }.map_err(|_| ())?;
        let canonical_keys = read_string_array(&mut env, raw_canonical_keys)?;
        let display_names = read_string_array(&mut env, raw_display_names)?;
        let locations = read_string_array(&mut env, raw_locations)?;
        let sizes = read_long_array(&mut env, raw_sizes)?;
        let modified_times = read_long_array(&mut env, raw_modified_times)?;

        let count = canonical_keys.len();
        if display_names.len() != count
            || locations.len() != count
            || sizes.len() != count
            || modified_times.len() != count
        {
            return Err(());
        }

        let mut files = Vec::with_capacity(count);
        for index in 0..count {
            let size_bytes = u64::try_from(sizes[index]).map_err(|_| ())?;
            let modified_time_ms = u64::try_from(modified_times[index]).map_err(|_| ())?;
            files.push(NativeFileMetadata {
                canonical_key: canonical_keys[index].clone(),
                display_name: display_names[index].clone(),
                relative_path: locations[index].clone(),
                size_bytes,
                modified_time_ms,
            });
        }

        let request = NativeDuplicateScanRequest {
            contract_version: DUPLICATE_SCAN_CONTRACT_VERSION,
            files,
            minimum_size_bytes: minimum_size_bytes as u64,
        };
        validate_request(&request).map_err(|_| ())?;
        let inputs = request.duplicate_inputs();
        let groups = build_candidate_groups(&inputs, request.minimum_size_bytes);
        let values = candidate_result_values(&groups).ok_or(())?;
        let array_length = i32::try_from(values.len()).map_err(|_| ())?;
        let array = env.new_long_array(array_length).map_err(|_| ())?;
        env.set_long_array_region(&array, 0, &values)
            .map_err(|_| ())?;
        Ok::<JLongArrayRaw, ()>(array.into_raw())
    }));

    match result {
        Ok(Ok(array)) => array,
        _ => core::ptr::null_mut(),
    }
}

/// Takes ownership of a detached Android file descriptor and fingerprints its content.
///
/// Kotlin must call ParcelFileDescriptor.detachFd() immediately before this
/// method and must never close or reuse the detached descriptor afterward.
/// Rust adopts the descriptor exactly once; the File closes it on every exit
/// path. Returns a lowercase SHA-256 fingerprint, or null on invalid input or
/// I/O failure.
///
/// Kotlin declaration:
/// `external fun nativeFingerprintDetachedDescriptor(fd: Int, expectedSize: Long): String?`
#[no_mangle]
pub extern "system" fn Java_io_github_bambi4k_oshootcleaner_RustNativeBridge_nativeFingerprintDetachedDescriptor(
    raw_env: *mut JniNativeEnv,
    _receiver: jobject,
    raw_fd: jint,
    expected_size: jlong,
) -> jstring {
    if raw_env.is_null() {
        return core::ptr::null_mut();
    }

    let result = catch_unwind(AssertUnwindSafe(|| {
        // SAFETY: this JNI entry point is called only with an fd returned by
        // ParcelFileDescriptor.detachFd(); ownership transfers to this call.
        let mut file = unsafe { take_owned_file_descriptor(raw_fd) }.map_err(|_| ())?;
        let expected_size = u64::try_from(expected_size).map_err(|_| ())?;
        let digest =
            content_fingerprint_cancellable(&mut file, expected_size, || false).map_err(|_| ())?;

        let env = unsafe { JNIEnv::from_raw(raw_env) }.map_err(|_| ())?;
        let value = env.new_string(digest).map_err(|_| ())?;
        Ok::<jstring, ()>(value.into_raw())
    }));

    match result {
        Ok(Ok(value)) => value,
        _ => core::ptr::null_mut(),
    }
}

/// Creates a session for native content verification after Kotlin has completed
/// the MediaStore and candidate-preparation stages.
#[no_mangle]
pub extern "system" fn Java_io_github_bambi4k_oshootcleaner_RustNativeBridge_nativeCreateVerificationSession(
    _env: *mut JniNativeEnv,
    _receiver: jobject,
) -> jlong {
    catch_unwind(|| as_jlong(registry().create_verification_session())).unwrap_or(0)
}

fn decode_candidate_groups(values: &[jlong], file_count: usize) -> Result<Vec<CandidateGroup>, ()> {
    let Some(&group_count) = values.first() else {
        return Err(());
    };
    let group_count = usize::try_from(group_count).map_err(|_| ())?;
    let mut cursor = 1usize;
    let mut groups = Vec::with_capacity(group_count);

    for _ in 0..group_count {
        if values.len().saturating_sub(cursor) < 2 {
            return Err(());
        }
        let size_bytes = u64::try_from(values[cursor]).map_err(|_| ())?;
        cursor += 1;
        let index_count = usize::try_from(values[cursor]).map_err(|_| ())?;
        cursor += 1;
        if index_count < 2 || index_count > values.len().saturating_sub(cursor) {
            return Err(());
        }

        let mut file_indices = Vec::with_capacity(index_count);
        let mut seen_indices = std::collections::HashSet::with_capacity(index_count);
        for &raw_index in &values[cursor..cursor + index_count] {
            let index = usize::try_from(raw_index).map_err(|_| ())?;
            if index >= file_count || !seen_indices.insert(index) {
                return Err(());
            }
            file_indices.push(index);
        }
        cursor += index_count;
        groups.push(CandidateGroup {
            file_indices,
            size_bytes,
            normalized_stem: String::new(),
            extension: String::new(),
        });
    }

    if cursor != values.len() {
        return Err(());
    }
    Ok(groups)
}

fn failure_status<E>(kind: &DuplicateHashFailureKind<E>) -> NativeStatusCode {
    match kind {
        DuplicateHashFailureKind::Open(_) | DuplicateHashFailureKind::Io(_) => {
            NativeStatusCode::IoFailure
        }
        DuplicateHashFailureKind::InvalidIndex | DuplicateHashFailureKind::MetadataMismatch => {
            NativeStatusCode::InvalidArgument
        }
    }
}

/// Verifies candidate file contents using a Kotlin descriptor-provider callback.
///
/// The callback must return a freshly detached, seekable descriptor for every
/// invocation. Rust adopts and closes each descriptor. Any open/read/seek
/// failure is retained in the encoded result so Kotlin can fall back to its
/// authoritative verifier rather than publishing partial native groups.
#[no_mangle]
pub extern "system" fn Java_io_github_bambi4k_oshootcleaner_RustNativeBridge_nativeVerifyDuplicateCandidates(
    raw_env: *mut JniNativeEnv,
    _receiver: jobject,
    handle: jlong,
    raw_sizes: jni::sys::jlongArray,
    raw_candidates: jni::sys::jlongArray,
    raw_provider: jobject,
) -> JLongArrayRaw {
    if raw_env.is_null()
        || handle <= 0
        || raw_sizes.is_null()
        || raw_candidates.is_null()
        || raw_provider.is_null()
    {
        return core::ptr::null_mut();
    }

    let result = catch_unwind(AssertUnwindSafe(|| {
        let mut env = unsafe { JNIEnv::from_raw(raw_env) }.map_err(|_| ())?;
        let sizes = read_long_array(&mut env, raw_sizes)?;
        let encoded_candidates = read_long_array(&mut env, raw_candidates)?;
        let mut file_sizes = Vec::with_capacity(sizes.len());
        for size in sizes {
            file_sizes.push(u64::try_from(size).map_err(|_| ())?);
        }
        let candidates = decode_candidate_groups(&encoded_candidates, file_sizes.len())?;
        let files = file_sizes
            .iter()
            .enumerate()
            .map(|(index, size_bytes)| DuplicateInput {
                canonical_key: index.to_string(),
                name: String::new(),
                size_bytes: *size_bytes,
                location: String::new(),
                modified_time_ms: 0,
            })
            .collect::<Vec<_>>();

        let session = registry().session(handle as u64).map_err(|_| ())?;
        let provider = unsafe { JObject::from_raw(raw_provider) };
        let verification = verify_candidate_files(&session, &files, &candidates, |index| {
            let callback = env.call_method(
                &provider,
                "openDetachedDescriptor",
                "(I)I",
                &[JValue::Int(index as jint)],
            );
            let raw_fd = match callback.and_then(|value| value.i()) {
                Ok(fd) if fd >= 0 => fd,
                _ => {
                    if env.exception_check().unwrap_or(false) {
                        let _ = env.exception_clear();
                    }
                    return Err(std::io::Error::other("Kotlin descriptor provider failed"));
                }
            };
            // SAFETY: the Kotlin callback transfers exclusive ownership
            // of this freshly detached descriptor to the native caller.
            let file = unsafe { take_owned_file_descriptor(raw_fd) }?;
            let reader_session = Arc::clone(&session);
            Ok(CancellableFile::new(file, move || {
                reader_session.is_cancelled()
            }))
        })
        .map_err(|_| ())?;

        #[cfg(target_os = "android")]
        for failure in &verification.failures {
            let size_bytes = file_sizes.get(failure.file_index).copied();
            log_native_verification_detail(&format!(
                "Native verification I/O detail: index={}, sizeBytes={:?}, stage={:?}, failure={:?}",
                failure.file_index,
                size_bytes,
                failure.stage,
                failure.kind
            ));
        }

        let failures = verification
            .failures
            .iter()
            .map(|failure| NativeFileFailure {
                file_index: u32::try_from(failure.file_index).unwrap_or(u32::MAX),
                stage: match failure.stage {
                    DuplicateHashStage::Fingerprint => NativeFailureStage::Fingerprint,
                    DuplicateHashStage::FullHash => NativeFailureStage::FullHash,
                },
                status: failure_status(&failure.kind),
            })
            .collect::<Vec<_>>();
        let groups = verification
            .groups
            .into_iter()
            .map(|group| {
                Some(NativeVerifiedGroup {
                    file_indices: group
                        .file_indices
                        .iter()
                        .map(|index| u32::try_from(*index).ok())
                        .collect::<Option<Vec<_>>>()?,
                    size_bytes: group.size_bytes,
                    wasted_bytes: group.wasted_bytes,
                })
            })
            .collect::<Option<Vec<_>>>()
            .ok_or(())?;

        session.finish().map_err(|_| ())?;
        let overall_status = if failures.is_empty() {
            NativeStatusCode::Ok
        } else if failures
            .iter()
            .any(|failure| matches!(failure.status, NativeStatusCode::IoFailure))
        {
            NativeStatusCode::IoFailure
        } else {
            NativeStatusCode::InvalidArgument
        };
        let result = NativeDuplicateScanResult {
            contract_version: DUPLICATE_SCAN_CONTRACT_VERSION,
            groups,
            failures,
            processed_operations: verification.processed_files,
            total_operations: verification.total_file_operations,
        };
        let values = result.encode(overall_status).ok_or(())?;
        let array = env
            .new_long_array(i32::try_from(values.len()).map_err(|_| ())?)
            .map_err(|_| ())?;
        env.set_long_array_region(&array, 0, &values)
            .map_err(|_| ())?;
        Ok::<JLongArrayRaw, ()>(array.into_raw())
    }));

    match result {
        Ok(Ok(array)) => array,
        _ => core::ptr::null_mut(),
    }
}

/// Filters an already-enumerated Kotlin MediaStore snapshot and returns original indices.
///
/// Kotlin remains responsible for collection queries and media-category selection.
/// Volume codes are supplied by the host; 0=internal, 1=removable, 2=unknown.
/// The returned LongArray contains original input indices in stable size-descending order.
#[no_mangle]
pub extern "system" fn Java_io_github_bambi4k_oshootcleaner_RustNativeBridge_nativeFilterLargeFiles(
    raw_env: *mut JniNativeEnv,
    _receiver: jobject,
    raw_uris: JObjectArrayRaw,
    raw_locations: JObjectArrayRaw,
    raw_sizes: jni::sys::jlongArray,
    raw_volume_codes: jni::sys::jintArray,
    threshold_bytes: jlong,
    include_internal: jni::sys::jboolean,
    include_sd_card: jni::sys::jboolean,
) -> JLongArrayRaw {
    if raw_env.is_null()
        || raw_uris.is_null()
        || raw_locations.is_null()
        || raw_sizes.is_null()
        || raw_volume_codes.is_null()
        || threshold_bytes < 0
    {
        return core::ptr::null_mut();
    }

    let result = catch_unwind(AssertUnwindSafe(|| {
        let mut env = unsafe { JNIEnv::from_raw(raw_env) }.map_err(|_| ())?;
        let uris = read_string_array(&mut env, raw_uris)?;
        let locations = read_string_array(&mut env, raw_locations)?;
        let sizes = read_long_array(&mut env, raw_sizes)?;
        let volume_codes = read_int_array(&mut env, raw_volume_codes)?;
        let count = uris.len();
        if locations.len() != count || sizes.len() != count || volume_codes.len() != count {
            return Err(());
        }

        let mut records = Vec::with_capacity(count);
        let mut original_indices = std::collections::HashMap::with_capacity(count);
        for index in 0..count {
            let size_bytes = u64::try_from(sizes[index]).map_err(|_| ())?;
            let volume = match volume_codes[index] {
                0 => StorageVolume::Internal,
                1 => StorageVolume::Removable,
                2 => StorageVolume::Unknown,
                _ => return Err(()),
            };
            original_indices.entry(uris[index].clone()).or_insert(index);
            records.push(MediaFileRecord {
                uri: uris[index].clone(),
                name: String::new(),
                location: locations[index].clone(),
                volume,
                size_bytes,
                modified_time_ms: 0,
                // The host has already selected the enabled MediaStore
                // collections, so category filtering is intentionally neutral.
                category: MediaCategory::Image,
            });
        }

        let scope = LargeFileScope {
            include_images: true,
            include_videos: true,
            include_audio: true,
            include_internal: include_internal != 0,
            include_sd_card: include_sd_card != 0,
            threshold_bytes: threshold_bytes as u64,
        };
        let filtered = filter_large_files(records, scope);
        let indices = filtered
            .iter()
            .map(|record| {
                original_indices
                    .get(&record.uri)
                    .and_then(|index| jlong::try_from(*index).ok())
                    .ok_or(())
            })
            .collect::<Result<Vec<_>, _>>()?;
        let array = env
            .new_long_array(i32::try_from(indices.len()).map_err(|_| ())?)
            .map_err(|_| ())?;
        env.set_long_array_region(&array, 0, &indices)
            .map_err(|_| ())?;
        Ok::<JLongArrayRaw, ()>(array.into_raw())
    }));

    match result {
        Ok(Ok(array)) => array,
        _ => core::ptr::null_mut(),
    }
}

/// Aggregates a completed Kotlin MediaStore.Downloads snapshot.
///
/// The result is [count, totalBytes, oldestTimestampMs]. Kotlin owns the
/// MediaStore query; Rust owns only the deterministic aggregation.
#[no_mangle]
pub extern "system" fn Java_io_github_bambi4k_oshootcleaner_RustNativeBridge_nativeSummarizeDownloads(
    raw_env: *mut JniNativeEnv,
    _receiver: jobject,
    raw_sizes: jni::sys::jlongArray,
    raw_timestamps_ms: jni::sys::jlongArray,
) -> JLongArrayRaw {
    if raw_env.is_null() || raw_sizes.is_null() || raw_timestamps_ms.is_null() {
        return core::ptr::null_mut();
    }

    let result = catch_unwind(AssertUnwindSafe(|| {
        let mut env = unsafe { JNIEnv::from_raw(raw_env) }.map_err(|_| ())?;
        let sizes = read_long_array(&mut env, raw_sizes)?;
        let timestamps = read_long_array(&mut env, raw_timestamps_ms)?;
        if sizes.len() != timestamps.len() {
            return Err(());
        }

        let rows = sizes
            .into_iter()
            .zip(timestamps)
            .map(|(size, timestamp)| {
                Ok((
                    u64::try_from(size).map_err(|_| ())?,
                    u64::try_from(timestamp).map_err(|_| ())?,
                ))
            })
            .collect::<Result<Vec<_>, ()>>()?;
        let summary = summarize_downloads(rows);
        let values = [
            jlong::try_from(summary.count).unwrap_or(jlong::MAX),
            jlong::try_from(summary.total_bytes).unwrap_or(jlong::MAX),
            jlong::try_from(summary.oldest_timestamp_ms).unwrap_or(jlong::MAX),
        ];
        let array = env.new_long_array(values.len() as i32).map_err(|_| ())?;
        env.set_long_array_region(&array, 0, &values)
            .map_err(|_| ())?;
        Ok::<JLongArrayRaw, ()>(array.into_raw())
    }));

    match result {
        Ok(Ok(array)) => array,
        _ => core::ptr::null_mut(),
    }
}

/// Calculates storage breakdown totals from Android-owned aggregate measurements.
///
/// Output: [apps, cache, media, downloads, other, hasUsageAccess, hasMediaAccess].
#[no_mangle]
pub extern "system" fn Java_io_github_bambi4k_oshootcleaner_RustNativeBridge_nativeCalculateStorageBreakdown(
    raw_env: *mut JniNativeEnv,
    _receiver: jobject,
    total_used_bytes: jlong,
    apps_bytes: jlong,
    cache_bytes: jlong,
    media_bytes: jlong,
    downloads_bytes: jlong,
    has_usage_access: jni::sys::jboolean,
    has_media_access: jni::sys::jboolean,
) -> JLongArrayRaw {
    if raw_env.is_null()
        || total_used_bytes < 0
        || apps_bytes < 0
        || cache_bytes < 0
        || media_bytes < 0
        || downloads_bytes < 0
        || has_usage_access > 1
        || has_media_access > 1
    {
        return core::ptr::null_mut();
    }

    let result = catch_unwind(AssertUnwindSafe(|| {
        let env = unsafe { JNIEnv::from_raw(raw_env) }.map_err(|_| ())?;
        let totals = crate::storage::StorageTotals {
            apps_bytes: u64::try_from(apps_bytes).map_err(|_| ())?,
            cache_bytes: u64::try_from(cache_bytes).map_err(|_| ())?,
            media_bytes: u64::try_from(media_bytes).map_err(|_| ())?,
            downloads_bytes: u64::try_from(downloads_bytes).map_err(|_| ())?,
            other_bytes: 0,
        };
        let breakdown = crate::storage_breakdown::calculate_storage_breakdown(
            u64::try_from(total_used_bytes).map_err(|_| ())?,
            totals,
            has_usage_access != 0,
            has_media_access != 0,
        );
        let values = [
            jlong::try_from(breakdown.apps_bytes).map_err(|_| ())?,
            jlong::try_from(breakdown.cache_bytes).map_err(|_| ())?,
            jlong::try_from(breakdown.photos_videos_bytes).map_err(|_| ())?,
            jlong::try_from(breakdown.downloads_bytes).map_err(|_| ())?,
            jlong::try_from(breakdown.other_bytes).map_err(|_| ())?,
            if breakdown.has_usage_access { 1 } else { 0 },
            if breakdown.has_media_access { 1 } else { 0 },
        ];
        let array = env.new_long_array(values.len() as i32).map_err(|_| ())?;
        env.set_long_array_region(&array, 0, &values)
            .map_err(|_| ())?;
        Ok::<JLongArrayRaw, ()>(array.into_raw())
    }));

    match result {
        Ok(Ok(array)) => array,
        _ => core::ptr::null_mut(),
    }
}

/// Builds the deterministic Rust app inventory from an Android-owned snapshot.
///
/// Output encoding: [rowCount, originalIndex, totalBytes, appBytes,
/// dataBytes, cacheBytes, isUserApp, ...].
#[no_mangle]
pub extern "system" fn Java_io_github_bambi4k_oshootcleaner_RustNativeBridge_nativeBuildAppInventory(
    raw_env: *mut JniNativeEnv,
    _receiver: jobject,
    raw_package_names: JObjectArrayRaw,
    raw_labels: JObjectArrayRaw,
    raw_flags: jni::sys::jintArray,
    raw_has_launcher: jni::sys::jintArray,
    raw_is_self: jni::sys::jintArray,
    raw_stats_available: jni::sys::jintArray,
    raw_app_bytes: jni::sys::jlongArray,
    raw_data_bytes: jni::sys::jlongArray,
    raw_cache_bytes: jni::sys::jlongArray,
) -> JLongArrayRaw {
    if raw_env.is_null()
        || raw_package_names.is_null()
        || raw_labels.is_null()
        || raw_flags.is_null()
        || raw_has_launcher.is_null()
        || raw_is_self.is_null()
        || raw_stats_available.is_null()
        || raw_app_bytes.is_null()
        || raw_data_bytes.is_null()
        || raw_cache_bytes.is_null()
    {
        return core::ptr::null_mut();
    }

    let result = catch_unwind(AssertUnwindSafe(|| {
        let mut env = unsafe { JNIEnv::from_raw(raw_env) }.map_err(|_| ())?;
        let package_names = read_string_array(&mut env, raw_package_names)?;
        let labels = read_string_array(&mut env, raw_labels)?;
        let flags = read_int_array(&mut env, raw_flags)?;
        let has_launcher = read_int_array(&mut env, raw_has_launcher)?;
        let is_self = read_int_array(&mut env, raw_is_self)?;
        let stats_available = read_int_array(&mut env, raw_stats_available)?;
        let app_bytes = read_long_array(&mut env, raw_app_bytes)?;
        let data_bytes = read_long_array(&mut env, raw_data_bytes)?;
        let cache_bytes = read_long_array(&mut env, raw_cache_bytes)?;

        let count = package_names.len();
        if labels.len() != count
            || flags.len() != count
            || has_launcher.len() != count
            || is_self.len() != count
            || stats_available.len() != count
            || app_bytes.len() != count
            || data_bytes.len() != count
            || cache_bytes.len() != count
        {
            return Err(());
        }

        let mut inputs = Vec::with_capacity(count);
        let mut original_indices = std::collections::HashMap::with_capacity(count);
        for index in 0..count {
            let launcher = match has_launcher[index] {
                0 => false,
                1 => true,
                _ => return Err(()),
            };
            let self_app = match is_self[index] {
                0 => false,
                1 => true,
                _ => return Err(()),
            };
            let stats = match stats_available[index] {
                0 => None,
                1 => Some(crate::applications::AppStorageSnapshot {
                    app_bytes: u64::try_from(app_bytes[index]).map_err(|_| ())?,
                    data_bytes: u64::try_from(data_bytes[index]).map_err(|_| ())?,
                    cache_bytes: u64::try_from(cache_bytes[index]).map_err(|_| ())?,
                }),
                _ => return Err(()),
            };
            if original_indices
                .insert(package_names[index].clone(), index)
                .is_some()
            {
                return Err(());
            }
            inputs.push((
                crate::applications::InstalledApp {
                    package_name: package_names[index].clone(),
                    label: labels[index].clone(),
                    flags: flags[index] as u32,
                    has_launcher: launcher,
                    is_self: self_app,
                },
                stats,
            ));
        }

        let inventory = crate::applications::build_app_inventory(inputs);
        let row_count = jlong::try_from(inventory.len()).map_err(|_| ())?;
        let mut values = Vec::with_capacity(1 + inventory.len().saturating_mul(6));
        values.push(row_count);
        for entry in inventory {
            let index = *original_indices.get(&entry.package_name).ok_or(())?;
            values.push(jlong::try_from(index).map_err(|_| ())?);
            values.push(jlong::try_from(entry.total_bytes).map_err(|_| ())?);
            values.push(jlong::try_from(entry.app_bytes).map_err(|_| ())?);
            values.push(jlong::try_from(entry.data_bytes).map_err(|_| ())?);
            values.push(jlong::try_from(entry.cache_bytes).map_err(|_| ())?);
            values.push(if entry.is_user_app { 1 } else { 0 });
        }

        let array = env
            .new_long_array(i32::try_from(values.len()).map_err(|_| ())?)
            .map_err(|_| ())?;
        env.set_long_array_region(&array, 0, &values)
            .map_err(|_| ())?;
        Ok::<JLongArrayRaw, ()>(array.into_raw())
    }));

    match result {
        Ok(Ok(array)) => array,
        _ => core::ptr::null_mut(),
    }
}

/// Filters foreign-app cache rows from an Android-owned package snapshot.
///
/// Output: [availabilityCode, unavailableStatsCount, entryCount,
/// originalIndex, cacheBytes, ...]. Availability: 0 available,
/// 1 Usage Access denied, 2 unsupported Android version.
#[no_mangle]
pub extern "system" fn Java_io_github_bambi4k_oshootcleaner_RustNativeBridge_nativeFindForeignCaches(
    raw_env: *mut JniNativeEnv,
    _receiver: jobject,
    raw_package_names: JObjectArrayRaw,
    raw_labels: JObjectArrayRaw,
    raw_cache_bytes: jni::sys::jlongArray,
    raw_is_self: jni::sys::jintArray,
    raw_label_available: jni::sys::jintArray,
    availability_code: jint,
    min_cache_bytes: jlong,
) -> JLongArrayRaw {
    if raw_env.is_null()
        || raw_package_names.is_null()
        || raw_labels.is_null()
        || raw_cache_bytes.is_null()
        || raw_is_self.is_null()
        || raw_label_available.is_null()
        || !(0..=2).contains(&availability_code)
        || min_cache_bytes < 0
    {
        return core::ptr::null_mut();
    }

    let result = catch_unwind(AssertUnwindSafe(|| {
        let mut env = unsafe { JNIEnv::from_raw(raw_env) }.map_err(|_| ())?;
        let package_names = read_string_array(&mut env, raw_package_names)?;
        let labels = read_string_array(&mut env, raw_labels)?;
        let cache_bytes = read_long_array(&mut env, raw_cache_bytes)?;
        let is_self = read_int_array(&mut env, raw_is_self)?;
        let label_available = read_int_array(&mut env, raw_label_available)?;
        let count = package_names.len();
        if labels.len() != count
            || cache_bytes.len() != count
            || is_self.len() != count
            || label_available.len() != count
        {
            return Err(());
        }

        let availability = match availability_code {
            0 => crate::foreign_cache::ForeignCacheAvailability::Available,
            1 => crate::foreign_cache::ForeignCacheAvailability::UsageAccessDenied,
            2 => crate::foreign_cache::ForeignCacheAvailability::UnsupportedAndroidVersion,
            _ => return Err(()),
        };

        let mut seen = std::collections::HashSet::with_capacity(count);
        let mut inputs = Vec::with_capacity(count);
        let mut original_indices = std::collections::HashMap::with_capacity(count);
        for index in 0..count {
            let self_app = match is_self[index] {
                0 => false,
                1 => true,
                _ => return Err(()),
            };
            let has_label = match label_available[index] {
                0 => false,
                1 => true,
                _ => return Err(()),
            };
            let cache = match cache_bytes[index] {
                -1 => None,
                value if value >= 0 => Some(u64::try_from(value).map_err(|_| ())?),
                _ => return Err(()),
            };
            if package_names[index].is_empty() || !seen.insert(package_names[index].clone()) {
                return Err(());
            }
            original_indices.insert(package_names[index].clone(), index);
            inputs.push(crate::foreign_cache::ForeignCacheInput {
                package_name: package_names[index].clone(),
                label: labels[index].clone(),
                is_self: self_app,
                cache_bytes: cache,
                label_available: has_label,
            });
        }

        let result = crate::foreign_cache::find_foreign_caches(
            availability,
            inputs,
            u64::try_from(min_cache_bytes).map_err(|_| ())?,
        );
        let mut values = Vec::with_capacity(3 + result.entries.len().saturating_mul(2));
        values.push(availability_code as jlong);
        values.push(jlong::try_from(result.unavailable_package_stats).map_err(|_| ())?);
        values.push(jlong::try_from(result.entries.len()).map_err(|_| ())?);
        for entry in result.entries {
            let index = *original_indices.get(&entry.package_name).ok_or(())?;
            values.push(jlong::try_from(index).map_err(|_| ())?);
            values.push(jlong::try_from(entry.cache_bytes).map_err(|_| ())?);
        }

        let array = env
            .new_long_array(i32::try_from(values.len()).map_err(|_| ())?)
            .map_err(|_| ())?;
        env.set_long_array_region(&array, 0, &values)
            .map_err(|_| ())?;
        Ok::<JLongArrayRaw, ()>(array.into_raw())
    }));

    match result {
        Ok(Ok(array)) => array,
        _ => core::ptr::null_mut(),
    }
}

/// Selects unused launcher apps from an Android-owned PackageManager/UsageStats snapshot.
///
/// Output: [entryCount, originalIndex, lastUsedMs, ...].
#[no_mangle]
pub extern "system" fn Java_io_github_bambi4k_oshootcleaner_RustNativeBridge_nativeFindUnusedApps(
    raw_env: *mut JniNativeEnv,
    _receiver: jobject,
    raw_package_names: JObjectArrayRaw,
    raw_flags: jni::sys::jintArray,
    raw_has_launcher: jni::sys::jintArray,
    raw_is_self: jni::sys::jintArray,
    raw_last_used_ms: jni::sys::jlongArray,
    now_ms: jlong,
    threshold_days: jint,
) -> JLongArrayRaw {
    if raw_env.is_null()
        || raw_package_names.is_null()
        || raw_flags.is_null()
        || raw_has_launcher.is_null()
        || raw_is_self.is_null()
        || raw_last_used_ms.is_null()
        || now_ms < 0
        || threshold_days < 0
    {
        return core::ptr::null_mut();
    }

    let result = catch_unwind(AssertUnwindSafe(|| {
        let mut env = unsafe { JNIEnv::from_raw(raw_env) }.map_err(|_| ())?;
        let package_names = read_string_array(&mut env, raw_package_names)?;
        let flags = read_int_array(&mut env, raw_flags)?;
        let has_launcher = read_int_array(&mut env, raw_has_launcher)?;
        let is_self = read_int_array(&mut env, raw_is_self)?;
        let last_used_ms = read_long_array(&mut env, raw_last_used_ms)?;
        let count = package_names.len();
        if flags.len() != count
            || has_launcher.len() != count
            || is_self.len() != count
            || last_used_ms.len() != count
        {
            return Err(());
        }

        let mut seen = std::collections::HashSet::with_capacity(count);
        let mut inputs = Vec::with_capacity(count);
        for index in 0..count {
            if package_names[index].is_empty() || !seen.insert(package_names[index].clone()) {
                return Err(());
            }
            let launcher = match has_launcher[index] {
                0 => false,
                1 => true,
                _ => return Err(()),
            };
            let self_app = match is_self[index] {
                0 => false,
                1 => true,
                _ => return Err(()),
            };
            let last_used = match last_used_ms[index] {
                -1 => None,
                value if value >= 0 => Some(value),
                _ => return Err(()),
            };
            inputs.push(crate::unused_apps::UnusedAppInput {
                package_name: package_names[index].clone(),
                flags: flags[index] as u32,
                has_launcher: launcher,
                is_self: self_app,
                last_used_ms: last_used,
            });
        }

        let entries = crate::unused_apps::find_unused_apps(
            inputs,
            now_ms,
            u32::try_from(threshold_days).map_err(|_| ())?,
        );
        let mut values = Vec::with_capacity(1 + entries.len().saturating_mul(2));
        values.push(jlong::try_from(entries.len()).map_err(|_| ())?);
        for entry in entries {
            values.push(jlong::try_from(entry.original_index).map_err(|_| ())?);
            values.push(entry.last_used_ms);
        }
        let array = env
            .new_long_array(i32::try_from(values.len()).map_err(|_| ())?)
            .map_err(|_| ())?;
        env.set_long_array_region(&array, 0, &values)
            .map_err(|_| ())?;
        Ok::<JLongArrayRaw, ()>(array.into_raw())
    }));

    match result {
        Ok(Ok(array)) => array,
        _ => core::ptr::null_mut(),
    }
}

/// Computes a battery estimate from Android percentage observations.
/// Output: [available, minutes, isCharging, confidencePermille, sampleCount, spanMs, batteryPercent].
#[no_mangle]
pub extern "system" fn Java_io_github_bambi4k_oshootcleaner_RustNativeBridge_nativeEstimateBatteryTrend(
    raw_env: *mut JniNativeEnv,
    _receiver: jobject,
    battery_percent: jint,
    is_charging: jint,
    timestamp_ms: jlong,
) -> JLongArrayRaw {
    if raw_env.is_null()
        || !(0..=100).contains(&battery_percent)
        || !matches!(is_charging, 0 | 1)
        || timestamp_ms < 0
    {
        return core::ptr::null_mut();
    }

    let result = catch_unwind(AssertUnwindSafe(|| {
        let estimator = BATTERY_TREND_ESTIMATOR
            .get_or_init(|| Mutex::new(crate::battery_trend::BatteryTrendEstimator::default()));
        let mut estimator = estimator.lock().map_err(|_| ())?;
        let estimate = estimator.compute(
            u8::try_from(battery_percent).map_err(|_| ())?,
            is_charging == 1,
            u64::try_from(timestamp_ms).map_err(|_| ())?,
        );
        let values = [
            if estimate.available { 1 } else { 0 },
            jlong::from(estimate.minutes),
            if estimate.is_charging { 1 } else { 0 },
            jlong::from(estimate.confidence_permille),
            jlong::from(estimate.sample_count),
            jlong::try_from(estimate.span_ms).map_err(|_| ())?,
            jlong::from(estimate.battery_percent),
        ];
        let env = unsafe { JNIEnv::from_raw(raw_env) }.map_err(|_| ())?;
        let array = env.new_long_array(values.len() as i32).map_err(|_| ())?;
        env.set_long_array_region(&array, 0, &values)
            .map_err(|_| ())?;
        Ok::<JLongArrayRaw, ()>(array.into_raw())
    }));

    match result {
        Ok(Ok(array)) => array,
        _ => core::ptr::null_mut(),
    }
}

/// Computes a battery estimate from an Android-owned sensor snapshot.
/// Output: [estimateAvailable, minutesRemaining, isCharging, minutesToFull, lastFullChargeMs, batteryPercent].
#[no_mangle]
pub extern "system" fn Java_io_github_bambi4k_oshootcleaner_RustNativeBridge_nativeEstimateBattery(
    raw_env: *mut JniNativeEnv,
    _receiver: jobject,
    battery_percent: jint,
    charge_counter_uah: jlong,
    current_now_ua: jint,
    is_charging: jint,
    timestamp_ms: jlong,
    last_full_charge_ms: jlong,
) -> JLongArrayRaw {
    if raw_env.is_null()
        || !(0..=100).contains(&battery_percent)
        || !matches!(is_charging, 0 | 1)
        || timestamp_ms < 0
        || last_full_charge_ms < 0
    {
        return core::ptr::null_mut();
    }

    let result = catch_unwind(AssertUnwindSafe(|| {
        let snapshot = crate::battery::BatterySnapshot {
            battery_percent: u8::try_from(battery_percent).map_err(|_| ())?,
            charge_counter_uah,
            current_now_ua,
            is_charging: is_charging == 1,
            timestamp_ms: u64::try_from(timestamp_ms).map_err(|_| ())?,
            last_full_charge_ms: u64::try_from(last_full_charge_ms).map_err(|_| ())?,
        };
        let estimator = BATTERY_ESTIMATOR
            .get_or_init(|| Mutex::new(crate::battery::BatteryEstimator::default()));
        let mut estimator = estimator.lock().map_err(|_| ())?;
        let estimate = estimator.compute(snapshot);
        let values = [
            if estimate.estimate_available { 1 } else { 0 },
            jlong::from(estimate.minutes_remaining),
            if estimate.is_charging { 1 } else { 0 },
            jlong::from(estimate.minutes_to_full),
            jlong::try_from(estimate.last_full_charge_ms).map_err(|_| ())?,
            jlong::from(estimate.battery_percent),
        ];
        let env = unsafe { JNIEnv::from_raw(raw_env) }.map_err(|_| ())?;
        let array = env.new_long_array(values.len() as i32).map_err(|_| ())?;
        env.set_long_array_region(&array, 0, &values)
            .map_err(|_| ())?;
        Ok::<JLongArrayRaw, ()>(array.into_raw())
    }));

    match result {
        Ok(Ok(array)) => array,
        _ => core::ptr::null_mut(),
    }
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

static ANALYSIS_RUN_REGISTRY: OnceLock<crate::analysis_run_sessions::AnalysisRunRegistry> =
    OnceLock::new();

fn analysis_run_registry() -> &'static crate::analysis_run_sessions::AnalysisRunRegistry {
    ANALYSIS_RUN_REGISTRY.get_or_init(crate::analysis_run_sessions::AnalysisRunRegistry::default)
}

fn analysis_stage(stage: jint) -> Option<crate::analysis_run::AnalysisStage> {
    use crate::analysis_run::AnalysisStage::*;
    match stage {
        1 => Some(OwnCache),
        2 => Some(LargeFiles),
        3 => Some(Downloads),
        4 => Some(Duplicates),
        5 => Some(UnusedApps),
        6 => Some(ForeignCaches),
        _ => None,
    }
}

fn analysis_status(status: crate::analysis_run::AnalysisRunStatus) -> jlong {
    use crate::analysis_run::AnalysisRunStatus::*;
    match status {
        Running => 1,
        Cancelling => 2,
        Cancelled => 3,
        Completed => 4,
        Failed => 5,
    }
}

fn analysis_stage_code(stage: Option<crate::analysis_run::AnalysisStage>) -> jlong {
    use crate::analysis_run::AnalysisStage::*;
    match stage {
        None => 0,
        Some(OwnCache) => 1,
        Some(LargeFiles) => 2,
        Some(Downloads) => 3,
        Some(Duplicates) => 4,
        Some(UnusedApps) => 5,
        Some(ForeignCaches) => 6,
    }
}

#[no_mangle]
pub extern "system" fn Java_io_github_bambi4k_oshootcleaner_RustNativeBridge_nativeCreateAnalysisRun(
    _env: *mut JniNativeEnv,
    _receiver: jobject,
) -> jlong {
    catch_unwind(|| as_jlong(analysis_run_registry().create())).unwrap_or(0)
}

#[no_mangle]
pub extern "system" fn Java_io_github_bambi4k_oshootcleaner_RustNativeBridge_nativeBeginAnalysisStage(
    _env: *mut JniNativeEnv,
    _receiver: jobject,
    handle: jlong,
    stage: jint,
) -> jint {
    if handle <= 0 {
        return NativeStatusCode::InvalidHandle as jint;
    }
    let Some(stage) = analysis_stage(stage) else {
        return NativeStatusCode::InvalidArgument as jint;
    };
    catch_unwind(AssertUnwindSafe(|| {
        analysis_run_registry()
            .session(handle as u64)
            .map_err(|_| NativeStatusCode::InvalidHandle)?
            .begin_stage(stage)
            .map_err(|error| match error {
                crate::analysis_run::AnalysisRunError::Cancelled => NativeStatusCode::Cancelled,
                crate::analysis_run::AnalysisRunError::InvalidTransition => {
                    NativeStatusCode::InvalidState
                }
            })
    }))
    .map(status_code)
    .unwrap_or(NativeStatusCode::InternalError as jint)
}

#[no_mangle]
pub extern "system" fn Java_io_github_bambi4k_oshootcleaner_RustNativeBridge_nativeCompleteAnalysisStage(
    _env: *mut JniNativeEnv,
    _receiver: jobject,
    handle: jlong,
    stage: jint,
) -> jint {
    if handle <= 0 {
        return NativeStatusCode::InvalidHandle as jint;
    }
    let Some(stage) = analysis_stage(stage) else {
        return NativeStatusCode::InvalidArgument as jint;
    };
    catch_unwind(AssertUnwindSafe(|| {
        analysis_run_registry()
            .session(handle as u64)
            .map_err(|_| NativeStatusCode::InvalidHandle)?
            .complete_stage(stage)
            .map_err(|error| match error {
                crate::analysis_run::AnalysisRunError::Cancelled => NativeStatusCode::Cancelled,
                crate::analysis_run::AnalysisRunError::InvalidTransition => {
                    NativeStatusCode::InvalidState
                }
            })
    }))
    .map(status_code)
    .unwrap_or(NativeStatusCode::InternalError as jint)
}

#[no_mangle]
pub extern "system" fn Java_io_github_bambi4k_oshootcleaner_RustNativeBridge_nativeFinishAnalysisRun(
    _env: *mut JniNativeEnv,
    _receiver: jobject,
    handle: jlong,
) -> jint {
    if handle <= 0 {
        return NativeStatusCode::InvalidHandle as jint;
    }
    catch_unwind(AssertUnwindSafe(|| {
        analysis_run_registry()
            .session(handle as u64)
            .map_err(|_| NativeStatusCode::InvalidHandle)?
            .finish()
            .map_err(|error| match error {
                crate::analysis_run::AnalysisRunError::Cancelled => NativeStatusCode::Cancelled,
                crate::analysis_run::AnalysisRunError::InvalidTransition => {
                    NativeStatusCode::InvalidState
                }
            })
    }))
    .map(status_code)
    .unwrap_or(NativeStatusCode::InternalError as jint)
}

#[no_mangle]
pub extern "system" fn Java_io_github_bambi4k_oshootcleaner_RustNativeBridge_nativeFailAnalysisRun(
    _env: *mut JniNativeEnv,
    _receiver: jobject,
    handle: jlong,
) -> jint {
    if handle <= 0 {
        return NativeStatusCode::InvalidHandle as jint;
    }
    catch_unwind(AssertUnwindSafe(|| {
        let session = analysis_run_registry()
            .session(handle as u64)
            .map_err(|_| NativeStatusCode::InvalidHandle)?;
        session.fail();
        Ok::<(), NativeStatusCode>(())
    }))
    .map(status_code)
    .unwrap_or(NativeStatusCode::InternalError as jint)
}

#[no_mangle]
pub extern "system" fn Java_io_github_bambi4k_oshootcleaner_RustNativeBridge_nativeCancelAnalysisRun(
    _env: *mut JniNativeEnv,
    _receiver: jobject,
    handle: jlong,
) -> jint {
    if handle <= 0 {
        return NativeStatusCode::InvalidHandle as jint;
    }
    catch_unwind(AssertUnwindSafe(|| {
        analysis_run_registry()
            .cancel(handle as u64)
            .map_err(|_| NativeStatusCode::InvalidHandle)
    }))
    .map(status_code)
    .unwrap_or(NativeStatusCode::InternalError as jint)
}

#[no_mangle]
pub extern "system" fn Java_io_github_bambi4k_oshootcleaner_RustNativeBridge_nativeAnalysisRunProgress(
    raw_env: *mut JniNativeEnv,
    _receiver: jobject,
    handle: jlong,
) -> JLongArrayRaw {
    if raw_env.is_null() || handle <= 0 {
        return core::ptr::null_mut();
    }
    let result = catch_unwind(AssertUnwindSafe(|| {
        analysis_run_registry().progress(handle as u64)
    }));
    let Ok(Ok(progress)) = result else {
        return core::ptr::null_mut();
    };
    let values = [
        as_jlong(progress.run_id),
        analysis_status(progress.status),
        analysis_stage_code(progress.current_stage),
        jlong::from(progress.completed_stages),
        jlong::from(progress.total_stages),
    ];
    let Ok(env) = (unsafe { JNIEnv::from_raw(raw_env) }) else {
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

#[no_mangle]
pub extern "system" fn Java_io_github_bambi4k_oshootcleaner_RustNativeBridge_nativeDestroyAnalysisRun(
    _env: *mut JniNativeEnv,
    _receiver: jobject,
    handle: jlong,
) -> jint {
    if handle <= 0 {
        return NativeStatusCode::InvalidHandle as jint;
    }
    catch_unwind(AssertUnwindSafe(|| {
        analysis_run_registry()
            .destroy(handle as u64)
            .map_err(|_| NativeStatusCode::InvalidHandle)
    }))
    .map(status_code)
    .unwrap_or(NativeStatusCode::InternalError as jint)
}
