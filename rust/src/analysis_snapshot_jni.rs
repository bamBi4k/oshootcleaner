//! JNI adapter for transferring Android-owned AnalysisResult values into Rust.
//!
//! The Kotlin host performs Android framework queries and serializes the
//! resulting records into parallel arrays. This module validates array shapes,
//! converts signed JVM values safely, and stores owned Rust records in the
//! snapshot registry. No Android classes or Compose types enter the core.

use core::ffi::c_void;
use jni::objects::{JIntArray, JLongArray, JObjectArray, JString};
use jni::sys::{jboolean, jint, jlong, jobject, jobjectArray, jlongArray, jintArray};
use jni::JNIEnv;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::OnceLock;

use crate::analysis::UnusedAppResult;
use crate::analysis_data_snapshot::{
    AnalysisDuplicateGroup, AnalysisFile, AnalysisPermissions,
    UnusedAppsData,
};
use crate::analysis_data_snapshot_registry::{
    AnalysisDataSnapshotRegistry, AnalysisDataSnapshotError,
};
use crate::analysis_snapshot::AnalysisSection;
use crate::foreign_cache::ForeignCacheEntry;
use crate::storage_scan::{CacheInfo, DownloadsInfo};

static SNAPSHOTS: OnceLock<AnalysisDataSnapshotRegistry> = OnceLock::new();

fn registry() -> &'static AnalysisDataSnapshotRegistry {
    SNAPSHOTS.get_or_init(AnalysisDataSnapshotRegistry::default)
}

fn status(result: Result<(), AnalysisDataSnapshotError>) -> jint {
    match result {
        Ok(()) => 0,
        Err(AnalysisDataSnapshotError::InvalidHandle) => 2,
        Err(AnalysisDataSnapshotError::Poisoned) => 6,
    }
}

fn strings(env: &mut JNIEnv<'_>, raw: jobjectArray) -> Result<Vec<String>, ()> {
    if raw.is_null() { return Err(()); }
    let array = unsafe { JObjectArray::from_raw(raw) };
    let length = env.get_array_length(&array).map_err(|_| ())?;
    let mut values = Vec::with_capacity(length as usize);
    for index in 0..length {
        let object = env.get_object_array_element(&array, index).map_err(|_| ())?;
        if object.is_null() { return Err(()); }
        let value = JString::from(object);
        let value = env.get_string(&value).map_err(|_| ())?;
        values.push(value.to_string_lossy().into_owned());
    }
    Ok(values)
}

fn longs(env: &mut JNIEnv<'_>, raw: jlongArray) -> Result<Vec<jlong>, ()> {
    if raw.is_null() { return Err(()); }
    let array = unsafe { JLongArray::from_raw(raw) };
    let length = env.get_array_length(&array).map_err(|_| ())?;
    let mut values = vec![0; length as usize];
    env.get_long_array_region(&array, 0, &mut values).map_err(|_| ())?;
    Ok(values)
}

fn ints(env: &mut JNIEnv<'_>, raw: jintArray) -> Result<Vec<jint>, ()> {
    if raw.is_null() { return Err(()); }
    let array = unsafe { JIntArray::from_raw(raw) };
    let length = env.get_array_length(&array).map_err(|_| ())?;
    let mut values = vec![0; length as usize];
    env.get_int_array_region(&array, 0, &mut values).map_err(|_| ())?;
    Ok(values)
}

fn files(
    uris: Vec<String>, names: Vec<String>, paths: Vec<String>, locations: Vec<String>,
    sizes: Vec<jlong>, media: Vec<jint>, modified: Vec<jlong>,
) -> Result<Vec<AnalysisFile>, ()> {
    let count = uris.len();
    if [names.len(), paths.len(), locations.len(), sizes.len(), media.len(), modified.len()]
        .into_iter().any(|length| length != count)
        || sizes.iter().any(|value| *value < 0)
        || modified.iter().any(|value| *value < 0)
        || media.iter().any(|value| !matches!(value, 0 | 1))
    { return Err(()); }
    Ok((0..count).map(|i| AnalysisFile {
        uri: uris[i].clone(), name: names[i].clone(), path: paths[i].clone(),
        location: locations[i].clone(), size_bytes: sizes[i] as u64,
        is_media: media[i] == 1, modified_time_ms: modified[i] as u64,
    }).collect())
}

fn with_env<T>(raw_env: *mut c_void, action: impl FnOnce(&mut JNIEnv<'_>) -> Result<T, ()>) -> Result<T, ()> {
    if raw_env.is_null() { return Err(()); }
    let mut env = unsafe { JNIEnv::from_raw(raw_env as *mut _) }.map_err(|_| ())?;
    action(&mut env)
}

#[no_mangle]
pub extern "system" fn Java_io_github_bambi4k_oshootcleaner_RustNativeBridge_nativeCreateAnalysisSnapshot(
    _env: *mut c_void, _receiver: jobject, generated_at_ms: jlong,
) -> jlong {
    if generated_at_ms < 0 { return 0; }
    catch_unwind(|| registry().create(generated_at_ms as u64).unwrap_or(0) as jlong).unwrap_or(0)
}

#[no_mangle]
pub extern "system" fn Java_io_github_bambi4k_oshootcleaner_RustNativeBridge_nativeDestroyAnalysisSnapshot(
    _env: *mut c_void, _receiver: jobject, handle: jlong,
) -> jint {
    if handle <= 0 { return 2; }
    catch_unwind(|| status(registry().destroy(handle as u64))).unwrap_or(6)
}

#[no_mangle]
pub extern "system" fn Java_io_github_bambi4k_oshootcleaner_RustNativeBridge_nativeSetAnalysisSnapshotPermissions(
    _env: *mut c_void, _receiver: jobject, handle: jlong, all_files: jboolean, usage: jboolean,
) -> jint {
    if handle <= 0 || !matches!(all_files, 0 | 1) || !matches!(usage, 0 | 1) { return 1; }
    catch_unwind(AssertUnwindSafe(|| registry().update(handle as u64, |snapshot| {
        snapshot.permissions = AnalysisPermissions {
            has_all_files_access: all_files == 1, has_usage_access: usage == 1,
        };
    }))).map(|result| status(result.map(|_| ()))).unwrap_or(6)
}

#[no_mangle]
pub extern "system" fn Java_io_github_bambi4k_oshootcleaner_RustNativeBridge_nativeSetAnalysisSnapshotCache(
    _env: *mut c_void, _receiver: jobject, handle: jlong,
    app_bytes: jlong, app_files: jint, external_bytes: jlong, external_files: jint,
    section_status: jint, failed_items: jlong,
) -> jint {
    if handle <= 0 || app_bytes < 0 || app_files < 0 || external_bytes < 0 || external_files < 0
        || !(0..=5).contains(&section_status) || failed_items < 0 { return 1; }
    catch_unwind(AssertUnwindSafe(|| registry().update(handle as u64, |snapshot| {
        let data = CacheInfo {
            app_cache_bytes: app_bytes as u64, app_cache_files: app_files as u64,
            external_cache_bytes: external_bytes as u64, external_cache_files: external_files as u64,
        };
        snapshot.cache = match section_status {
            0 => AnalysisSection::not_run(),
            1 => AnalysisSection::complete(data),
            2 => AnalysisSection::partial(data, failed_items as u64),
            3 => AnalysisSection::permission_denied(),
            4 => AnalysisSection::unsupported(),
            _ => AnalysisSection::failed(Some(data)),
        };
    }))).map(|result| status(result.map(|_| ()))).unwrap_or(6)
}

#[no_mangle]
pub extern "system" fn Java_io_github_bambi4k_oshootcleaner_RustNativeBridge_nativeSetAnalysisSnapshotDownloads(
    _env: *mut c_void, _receiver: jobject, handle: jlong,
    count: jlong, total_bytes: jlong, oldest_timestamp_ms: jlong,
    section_status: jint, failed_items: jlong,
) -> jint {
    if handle <= 0 || count < 0 || total_bytes < 0 || oldest_timestamp_ms < 0
        || !(0..=5).contains(&section_status) || failed_items < 0 { return 1; }
    catch_unwind(AssertUnwindSafe(|| registry().update(handle as u64, |snapshot| {
        let data = DownloadsInfo {
            count: count as u64, total_bytes: total_bytes as u64,
            oldest_timestamp_ms: oldest_timestamp_ms as u64,
        };
        snapshot.downloads = match section_status {
            0 => AnalysisSection::not_run(),
            1 => AnalysisSection::complete(data),
            2 => AnalysisSection::partial(data, failed_items as u64),
            3 => AnalysisSection::permission_denied(),
            4 => AnalysisSection::unsupported(),
            _ => AnalysisSection::failed(Some(data)),
        };
    }))).map(|result| status(result.map(|_| ()))).unwrap_or(6)
}

#[no_mangle]
pub extern "system" fn Java_io_github_bambi4k_oshootcleaner_RustNativeBridge_nativeSetAnalysisSnapshotLargeFiles(
    raw_env: *mut c_void, _receiver: jobject, handle: jlong,
    uris: jobjectArray, names: jobjectArray, paths: jobjectArray, locations: jobjectArray,
    sizes: jlongArray, media: jintArray, modified: jlongArray, section_status: jint, failed_items: jlong,
) -> jint {
    if handle <= 0 || !(0..=5).contains(&section_status) || failed_items < 0 { return 1; }
    let result = catch_unwind(AssertUnwindSafe(|| with_env(raw_env, |env| {
        let rows = files(strings(env, uris)?, strings(env, names)?, strings(env, paths)?,
            strings(env, locations)?, longs(env, sizes)?, ints(env, media)?, longs(env, modified)?)?;
        registry().update(handle as u64, |snapshot| {
            snapshot.large_files = match section_status {
                0 => AnalysisSection::not_run(),
                1 => AnalysisSection::complete(rows),
                2 => AnalysisSection::partial(rows, failed_items as u64),
                3 => AnalysisSection::permission_denied(),
                4 => AnalysisSection::unsupported(),
                _ => AnalysisSection::failed(Some(rows)),
            };
        }).map_err(|_| ())?;
        Ok(())
    })));
    match result { Ok(Ok(())) => 0, Ok(Err(())) => 1, Err(_) => 6 }
}

#[no_mangle]
pub extern "system" fn Java_io_github_bambi4k_oshootcleaner_RustNativeBridge_nativeSetAnalysisSnapshotDuplicates(
    raw_env: *mut c_void, _receiver: jobject, handle: jlong,
    hashes: jobjectArray, group_sizes: jlongArray, wasted: jlongArray, offsets: jintArray,
    uris: jobjectArray, names: jobjectArray, paths: jobjectArray, locations: jobjectArray,
    file_sizes: jlongArray, media: jintArray, modified: jlongArray,
    section_status: jint, failed_items: jlong,
) -> jint {
    if handle <= 0 || !(0..=5).contains(&section_status) || failed_items < 0 { return 1; }
    let result = catch_unwind(AssertUnwindSafe(|| with_env(raw_env, |env| {
        let hashes = strings(env, hashes)?;
        let group_sizes = longs(env, group_sizes)?;
        let wasted = longs(env, wasted)?;
        let offsets = ints(env, offsets)?;
        let rows = files(strings(env, uris)?, strings(env, names)?, strings(env, paths)?,
            strings(env, locations)?, longs(env, file_sizes)?, ints(env, media)?, longs(env, modified)?)?;
        if hashes.len() != group_sizes.len() || hashes.len() != wasted.len()
            || offsets.len() != hashes.len() + 1 || offsets.first() != Some(&0)
            || offsets.last().copied() != Some(rows.len() as jint)
            || group_sizes.iter().chain(wasted.iter()).any(|value| *value < 0)
            || offsets.windows(2).any(|pair| pair[0] < 0 || pair[1] < pair[0])
        { return Err(()); }
        let mut groups = Vec::with_capacity(hashes.len());
        for i in 0..hashes.len() {
            let start = offsets[i] as usize;
            let end = offsets[i + 1] as usize;
            if end > rows.len() || end - start < 2
                || rows[start..end].iter().any(|file| file.size_bytes != group_sizes[i] as u64)
            { return Err(()); }
            groups.push(AnalysisDuplicateGroup {
                hash: hashes[i].clone(), size_bytes: group_sizes[i] as u64,
                wasted_bytes: wasted[i] as u64, files: rows[start..end].to_vec(),
            });
        }
        registry().update(handle as u64, |snapshot| {
            snapshot.duplicates = match section_status {
                0 => AnalysisSection::not_run(),
                1 => AnalysisSection::complete(groups),
                2 => AnalysisSection::partial(groups, failed_items as u64),
                3 => AnalysisSection::permission_denied(),
                4 => AnalysisSection::unsupported(),
                _ => AnalysisSection::failed(Some(groups)),
            };
        }).map_err(|_| ())?;
        Ok(())
    })));
    match result { Ok(Ok(())) => 0, Ok(Err(())) => 1, Err(_) => 6 }
}

#[no_mangle]
pub extern "system" fn Java_io_github_bambi4k_oshootcleaner_RustNativeBridge_nativeSetAnalysisSnapshotUnusedApps(
    raw_env: *mut c_void, _receiver: jobject, handle: jlong,
    packages: jobjectArray, labels: jobjectArray, last_used: jlongArray,
    insufficient_history: jboolean, days_available: jint, section_status: jint, failed_items: jlong,
) -> jint {
    if handle <= 0 || !matches!(insufficient_history, 0 | 1) || days_available < 0
        || !(0..=5).contains(&section_status) || failed_items < 0 { return 1; }
    let result = catch_unwind(AssertUnwindSafe(|| with_env(raw_env, |env| {
        let packages = strings(env, packages)?;
        let labels = strings(env, labels)?;
        let times = longs(env, last_used)?;
        if packages.len() != labels.len() || packages.len() != times.len()
            || times.iter().any(|value| *value < 0) { return Err(()); }
        let data = UnusedAppsData {
            apps: (0..packages.len()).map(|i| UnusedAppResult {
                package_name: packages[i].clone(), label: labels[i].clone(),
                last_used_ms: times[i] as u64,
            }).collect(),
            insufficient_history: insufficient_history == 1,
            days_of_history_available: days_available as u32,
        };
        registry().update(handle as u64, |snapshot| {
            snapshot.unused_apps = match section_status {
                0 => AnalysisSection::not_run(),
                1 => AnalysisSection::complete(data),
                2 => AnalysisSection::partial(data, failed_items as u64),
                3 => AnalysisSection::permission_denied(),
                4 => AnalysisSection::unsupported(),
                _ => AnalysisSection::failed(Some(data)),
            };
        }).map_err(|_| ())?;
        Ok(())
    })));
    match result { Ok(Ok(())) => 0, Ok(Err(())) => 1, Err(_) => 6 }
}

#[no_mangle]
pub extern "system" fn Java_io_github_bambi4k_oshootcleaner_RustNativeBridge_nativeSetAnalysisSnapshotForeignCaches(
    raw_env: *mut c_void, _receiver: jobject, handle: jlong,
    packages: jobjectArray, labels: jobjectArray, cache_bytes: jlongArray,
    section_status: jint, failed_items: jlong,
) -> jint {
    if handle <= 0 || !(0..=5).contains(&section_status) || failed_items < 0 { return 1; }
    let result = catch_unwind(AssertUnwindSafe(|| with_env(raw_env, |env| {
        let packages = strings(env, packages)?;
        let labels = strings(env, labels)?;
        let bytes = longs(env, cache_bytes)?;
        if packages.len() != labels.len() || packages.len() != bytes.len()
            || bytes.iter().any(|value| *value < 0) { return Err(()); }
        let rows = (0..packages.len()).map(|i| ForeignCacheEntry {
            package_name: packages[i].clone(), label: labels[i].clone(),
            cache_bytes: bytes[i] as u64,
        }).collect::<Vec<_>>();
        registry().update(handle as u64, |snapshot| {
            snapshot.foreign_caches = match section_status {
                0 => AnalysisSection::not_run(),
                1 => AnalysisSection::complete(rows),
                2 => AnalysisSection::partial(rows, failed_items as u64),
                3 => AnalysisSection::permission_denied(),
                4 => AnalysisSection::unsupported(),
                _ => AnalysisSection::failed(Some(rows)),
            };
        }).map_err(|_| ())?;
        Ok(())
    })));
    match result { Ok(Ok(())) => 0, Ok(Err(())) => 1, Err(_) => 6 }
}

#[no_mangle]
pub extern "system" fn Java_io_github_bambi4k_oshootcleaner_RustNativeBridge_nativeAnalysisSnapshotSummary(
    raw_env: *mut c_void, _receiver: jobject, handle: jlong,
) -> jlongArray {
    if raw_env.is_null() || handle <= 0 { return std::ptr::null_mut(); }
    let snapshot = match catch_unwind(|| registry().snapshot(handle as u64)) {
        Ok(Ok(value)) => value, _ => return std::ptr::null_mut(),
    };
    let values = [
        snapshot.generated_at_ms.min(jlong::MAX as u64) as jlong,
        snapshot.available_section_count() as jlong,
        if snapshot.is_fully_complete() { 1 } else { 0 },
        snapshot.record_count().min(jlong::MAX as u64) as jlong,
        if snapshot.permissions.has_all_files_access { 1 } else { 0 },
        if snapshot.permissions.has_usage_access { 1 } else { 0 },
    ];
    let Ok(mut env) = (unsafe { JNIEnv::from_raw(raw_env as *mut _) }) else { return std::ptr::null_mut(); };
    let Ok(array) = env.new_long_array(values.len() as i32) else { return std::ptr::null_mut(); };
    if env.set_long_array_region(&array, 0, &values).is_err() { return std::ptr::null_mut(); }
    array.into_raw()
}
