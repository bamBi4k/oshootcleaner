//! JNI adapter for transferring Android-owned AnalysisResult values into Rust.
//!
//! The Kotlin host performs Android framework queries and serializes the
//! resulting records into parallel arrays. This module validates array shapes,
//! converts signed JVM values safely, and stores owned Rust records in the
//! snapshot registry. No Android classes or Compose types enter the core.

use core::ffi::c_void;
use jni::objects::{JIntArray, JLongArray, JObject, JObjectArray, JString};
use jni::sys::{jboolean, jint, jintArray, jlong, jlongArray, jobject, jobjectArray};
use jni::JNIEnv;
use std::collections::HashSet;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::OnceLock;

use crate::analysis::UnusedAppResult;
use crate::analysis_data_snapshot::{
    AnalysisDuplicateGroup, AnalysisFile, AnalysisPermissions, UnusedAppsData,
};
use crate::analysis_data_snapshot_registry::{
    AnalysisDataSnapshotError, AnalysisDataSnapshotRegistry,
};
use crate::analysis_deletion::prune_analysis_snapshot;
use crate::analysis_list_projection::project_analysis_lists;
use crate::analysis_snapshot::AnalysisSection;
use crate::foreign_cache::ForeignCacheEntry;
use crate::sorting::AnalysisSort;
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
    if raw.is_null() {
        return Err(());
    }
    let array = unsafe { JObjectArray::from_raw(raw) };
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

fn longs(env: &mut JNIEnv<'_>, raw: jlongArray) -> Result<Vec<jlong>, ()> {
    if raw.is_null() {
        return Err(());
    }
    let array = unsafe { JLongArray::from_raw(raw) };
    let length = env.get_array_length(&array).map_err(|_| ())?;
    let mut values = vec![0; length as usize];
    env.get_long_array_region(&array, 0, &mut values)
        .map_err(|_| ())?;
    Ok(values)
}

fn ints(env: &mut JNIEnv<'_>, raw: jintArray) -> Result<Vec<jint>, ()> {
    if raw.is_null() {
        return Err(());
    }
    let array = unsafe { JIntArray::from_raw(raw) };
    let length = env.get_array_length(&array).map_err(|_| ())?;
    let mut values = vec![0; length as usize];
    env.get_int_array_region(&array, 0, &mut values)
        .map_err(|_| ())?;
    Ok(values)
}

fn files(
    uris: Vec<String>,
    names: Vec<String>,
    paths: Vec<String>,
    locations: Vec<String>,
    sizes: Vec<jlong>,
    media: Vec<jint>,
    modified: Vec<jlong>,
) -> Result<Vec<AnalysisFile>, ()> {
    let count = uris.len();
    if [
        names.len(),
        paths.len(),
        locations.len(),
        sizes.len(),
        media.len(),
        modified.len(),
    ]
    .into_iter()
    .any(|length| length != count)
        || sizes.iter().any(|value| *value < 0)
        || modified.iter().any(|value| *value < 0)
        || media.iter().any(|value| !matches!(value, 0 | 1))
    {
        return Err(());
    }
    Ok((0..count)
        .map(|i| AnalysisFile {
            uri: uris[i].clone(),
            name: names[i].clone(),
            path: paths[i].clone(),
            location: locations[i].clone(),
            size_bytes: sizes[i] as u64,
            is_media: media[i] == 1,
            modified_time_ms: modified[i] as u64,
        })
        .collect())
}

fn with_env<T>(
    raw_env: *mut c_void,
    action: impl FnOnce(&mut JNIEnv<'_>) -> Result<T, ()>,
) -> Result<T, ()> {
    if raw_env.is_null() {
        return Err(());
    }
    let mut env = unsafe { JNIEnv::from_raw(raw_env as *mut _) }.map_err(|_| ())?;
    action(&mut env)
}

#[no_mangle]
pub extern "system" fn Java_io_github_bambi4k_oshootcleaner_RustNativeBridge_nativeCreateAnalysisSnapshot(
    _env: *mut c_void,
    _receiver: jobject,
    generated_at_ms: jlong,
) -> jlong {
    if generated_at_ms < 0 {
        return 0;
    }
    catch_unwind(|| registry().create(generated_at_ms as u64).unwrap_or(0) as jlong).unwrap_or(0)
}

#[no_mangle]
pub extern "system" fn Java_io_github_bambi4k_oshootcleaner_RustNativeBridge_nativeDestroyAnalysisSnapshot(
    _env: *mut c_void,
    _receiver: jobject,
    handle: jlong,
) -> jint {
    if handle <= 0 {
        return 2;
    }
    catch_unwind(|| status(registry().destroy(handle as u64))).unwrap_or(6)
}

#[no_mangle]
pub extern "system" fn Java_io_github_bambi4k_oshootcleaner_RustNativeBridge_nativeSetAnalysisSnapshotPermissions(
    _env: *mut c_void,
    _receiver: jobject,
    handle: jlong,
    all_files: jboolean,
    usage: jboolean,
) -> jint {
    if handle <= 0 || !matches!(all_files, 0 | 1) || !matches!(usage, 0 | 1) {
        return 1;
    }
    catch_unwind(AssertUnwindSafe(|| {
        registry().update(handle as u64, |snapshot| {
            snapshot.permissions = AnalysisPermissions {
                has_all_files_access: all_files == 1,
                has_usage_access: usage == 1,
            };
        })
    }))
    .map(|result| status(result.map(|_| ())))
    .unwrap_or(6)
}

#[no_mangle]
pub extern "system" fn Java_io_github_bambi4k_oshootcleaner_RustNativeBridge_nativeSetAnalysisSnapshotCache(
    _env: *mut c_void,
    _receiver: jobject,
    handle: jlong,
    app_bytes: jlong,
    app_files: jint,
    external_bytes: jlong,
    external_files: jint,
    section_status: jint,
    failed_items: jlong,
) -> jint {
    if handle <= 0
        || app_bytes < 0
        || app_files < 0
        || external_bytes < 0
        || external_files < 0
        || !(0..=5).contains(&section_status)
        || failed_items < 0
        || (section_status == 2 && failed_items == 0)
        || (section_status != 2 && failed_items != 0)
    {
        return 1;
    }
    catch_unwind(AssertUnwindSafe(|| {
        registry().update(handle as u64, |snapshot| {
            let data = CacheInfo {
                app_cache_bytes: app_bytes as u64,
                app_cache_files: app_files as u64,
                external_cache_bytes: external_bytes as u64,
                external_cache_files: external_files as u64,
            };
            snapshot.cache = match section_status {
                0 => AnalysisSection::not_run(),
                1 => AnalysisSection::complete(data),
                2 => AnalysisSection::partial(data, failed_items as u64),
                3 => AnalysisSection::permission_denied(),
                4 => AnalysisSection::unsupported(),
                _ => AnalysisSection::failed(Some(data)),
            };
        })
    }))
    .map(|result| status(result.map(|_| ())))
    .unwrap_or(6)
}

#[no_mangle]
pub extern "system" fn Java_io_github_bambi4k_oshootcleaner_RustNativeBridge_nativeSetAnalysisSnapshotDownloads(
    _env: *mut c_void,
    _receiver: jobject,
    handle: jlong,
    count: jlong,
    total_bytes: jlong,
    oldest_timestamp_ms: jlong,
    has_data: jboolean,
    section_status: jint,
    failed_items: jlong,
) -> jint {
    if handle <= 0
        || count < 0
        || total_bytes < 0
        || oldest_timestamp_ms < 0
        || !matches!(has_data, 0 | 1)
        || !(0..=5).contains(&section_status)
        || failed_items < 0
        || ((section_status == 1 || section_status == 2) && has_data != 1)
        || ((section_status == 0 || section_status == 3 || section_status == 4) && has_data != 0)
        || (section_status != 2 && failed_items != 0)
        || (section_status == 2 && failed_items == 0)
    {
        return 1;
    }
    catch_unwind(AssertUnwindSafe(|| {
        registry().update(handle as u64, |snapshot| {
            let data = DownloadsInfo {
                count: count as u64,
                total_bytes: total_bytes as u64,
                oldest_timestamp_ms: oldest_timestamp_ms as u64,
            };
            snapshot.downloads = match section_status {
                0 => AnalysisSection::not_run(),
                1 => AnalysisSection::complete(data),
                2 => AnalysisSection::partial(data, failed_items as u64),
                3 => AnalysisSection::permission_denied(),
                4 => AnalysisSection::unsupported(),
                _ => AnalysisSection::failed(if has_data == 1 { Some(data) } else { None }),
            };
        })
    }))
    .map(|result| status(result.map(|_| ())))
    .unwrap_or(6)
}

#[no_mangle]
pub extern "system" fn Java_io_github_bambi4k_oshootcleaner_RustNativeBridge_nativeSetAnalysisSnapshotLargeFiles(
    raw_env: *mut c_void,
    _receiver: jobject,
    handle: jlong,
    uris: jobjectArray,
    names: jobjectArray,
    paths: jobjectArray,
    locations: jobjectArray,
    sizes: jlongArray,
    media: jintArray,
    modified: jlongArray,
    has_data: jboolean,
    section_status: jint,
    failed_items: jlong,
) -> jint {
    if handle <= 0
        || !matches!(has_data, 0 | 1)
        || !(0..=5).contains(&section_status)
        || failed_items < 0
        || (section_status == 2 && failed_items == 0)
        || (section_status != 2 && failed_items != 0)
    {
        return 1;
    }
    let result = catch_unwind(AssertUnwindSafe(|| {
        with_env(raw_env, |env| {
            let rows = files(
                strings(env, uris)?,
                strings(env, names)?,
                strings(env, paths)?,
                strings(env, locations)?,
                longs(env, sizes)?,
                ints(env, media)?,
                longs(env, modified)?,
            )?;
            registry()
                .update(handle as u64, |snapshot| {
                    snapshot.large_files = match section_status {
                        0 => AnalysisSection::not_run(),
                        1 => AnalysisSection::complete(rows),
                        2 => AnalysisSection::partial(rows, failed_items as u64),
                        3 => AnalysisSection::permission_denied(),
                        4 => AnalysisSection::unsupported(),
                        _ => AnalysisSection::failed(if has_data == 1 { Some(rows) } else { None }),
                    };
                })
                .map_err(|_| ())?;
            Ok(())
        })
    }));
    match result {
        Ok(Ok(())) => 0,
        Ok(Err(())) => 1,
        Err(_) => 6,
    }
}

#[no_mangle]
pub extern "system" fn Java_io_github_bambi4k_oshootcleaner_RustNativeBridge_nativeSetAnalysisSnapshotDuplicates(
    raw_env: *mut c_void,
    _receiver: jobject,
    handle: jlong,
    hashes: jobjectArray,
    group_sizes: jlongArray,
    wasted: jlongArray,
    offsets: jintArray,
    uris: jobjectArray,
    names: jobjectArray,
    paths: jobjectArray,
    locations: jobjectArray,
    file_sizes: jlongArray,
    media: jintArray,
    modified: jlongArray,
    has_data: jboolean,
    section_status: jint,
    failed_items: jlong,
) -> jint {
    if handle <= 0
        || !(0..=5).contains(&section_status)
        || failed_items < 0
        || !(0..=1).contains(&has_data)
        || (section_status == 2 && failed_items == 0)
        || (section_status != 2 && failed_items != 0)
        || ((section_status == 1 || section_status == 2) && has_data != 1)
        || ((section_status == 0 || section_status == 3 || section_status == 4) && has_data != 0)
    {
        return 1;
    }
    let result = catch_unwind(AssertUnwindSafe(|| {
        with_env(raw_env, |env| {
            let hashes = strings(env, hashes)?;
            let group_sizes = longs(env, group_sizes)?;
            let wasted = longs(env, wasted)?;
            let offsets = ints(env, offsets)?;
            let rows = files(
                strings(env, uris)?,
                strings(env, names)?,
                strings(env, paths)?,
                strings(env, locations)?,
                longs(env, file_sizes)?,
                ints(env, media)?,
                longs(env, modified)?,
            )?;
            if hashes.len() != group_sizes.len()
                || hashes.len() != wasted.len()
                || offsets.len() != hashes.len() + 1
                || offsets.first() != Some(&0)
                || offsets.last().copied() != Some(rows.len() as jint)
                || group_sizes
                    .iter()
                    .chain(wasted.iter())
                    .any(|value| *value < 0)
                || offsets
                    .windows(2)
                    .any(|pair| pair[0] < 0 || pair[1] < pair[0])
            {
                return Err(());
            }
            let mut groups = Vec::with_capacity(hashes.len());
            for i in 0..hashes.len() {
                let start = offsets[i] as usize;
                let end = offsets[i + 1] as usize;
                if end > rows.len()
                    || end - start < 2
                    || rows[start..end]
                        .iter()
                        .any(|file| file.size_bytes != group_sizes[i] as u64)
                {
                    return Err(());
                }
                groups.push(AnalysisDuplicateGroup {
                    hash: hashes[i].clone(),
                    size_bytes: group_sizes[i] as u64,
                    wasted_bytes: wasted[i] as u64,
                    files: rows[start..end].to_vec(),
                });
            }
            registry()
                .update(handle as u64, |snapshot| {
                    snapshot.duplicates = match section_status {
                        0 => AnalysisSection::not_run(),
                        1 => AnalysisSection::complete(groups),
                        2 => AnalysisSection::partial(groups, failed_items as u64),
                        3 => AnalysisSection::permission_denied(),
                        4 => AnalysisSection::unsupported(),
                        _ => {
                            AnalysisSection::failed(if has_data == 1 { Some(groups) } else { None })
                        }
                    };
                })
                .map_err(|_| ())?;
            Ok(())
        })
    }));
    match result {
        Ok(Ok(())) => 0,
        Ok(Err(())) => 1,
        Err(_) => 6,
    }
}

#[no_mangle]
pub extern "system" fn Java_io_github_bambi4k_oshootcleaner_RustNativeBridge_nativeSetAnalysisSnapshotUnusedApps(
    raw_env: *mut c_void,
    _receiver: jobject,
    handle: jlong,
    packages: jobjectArray,
    labels: jobjectArray,
    last_used: jlongArray,
    insufficient_history: jboolean,
    days_available: jint,
    has_data: jboolean,
    section_status: jint,
    failed_items: jlong,
) -> jint {
    if handle <= 0
        || !matches!(insufficient_history, 0 | 1)
        || days_available < 0
        || !matches!(has_data, 0 | 1)
        || !(0..=5).contains(&section_status)
        || failed_items < 0
        || ((section_status == 1 || section_status == 2) && has_data != 1)
        || ((section_status == 0 || section_status == 3 || section_status == 4) && has_data != 0)
        || (section_status != 2 && failed_items != 0)
        || (section_status == 2 && failed_items == 0)
    {
        return 1;
    }
    let result = catch_unwind(AssertUnwindSafe(|| {
        with_env(raw_env, |env| {
            let packages = strings(env, packages)?;
            let labels = strings(env, labels)?;
            let times = longs(env, last_used)?;
            if packages.len() != labels.len()
                || packages.len() != times.len()
                || times.iter().any(|value| *value < 0)
            {
                return Err(());
            }
            let data = UnusedAppsData {
                apps: (0..packages.len())
                    .map(|i| UnusedAppResult {
                        package_name: packages[i].clone(),
                        label: labels[i].clone(),
                        last_used_ms: times[i] as u64,
                    })
                    .collect(),
                insufficient_history: insufficient_history == 1,
                days_of_history_available: days_available as u32,
            };
            registry()
                .update(handle as u64, |snapshot| {
                    snapshot.unused_apps = match section_status {
                        0 => AnalysisSection::not_run(),
                        1 => AnalysisSection::complete(data),
                        2 => AnalysisSection::partial(data, failed_items as u64),
                        3 => AnalysisSection::permission_denied(),
                        4 => AnalysisSection::unsupported(),
                        _ => AnalysisSection::failed(if has_data == 1 { Some(data) } else { None }),
                    };
                })
                .map_err(|_| ())?;
            Ok(())
        })
    }));
    match result {
        Ok(Ok(())) => 0,
        Ok(Err(())) => 1,
        Err(_) => 6,
    }
}

#[no_mangle]
pub extern "system" fn Java_io_github_bambi4k_oshootcleaner_RustNativeBridge_nativeSetAnalysisSnapshotForeignCaches(
    raw_env: *mut c_void,
    _receiver: jobject,
    handle: jlong,
    packages: jobjectArray,
    labels: jobjectArray,
    cache_bytes: jlongArray,
    section_status: jint,
    failed_items: jlong,
) -> jint {
    if handle <= 0 || !(0..=5).contains(&section_status) || failed_items < 0 {
        return 1;
    }
    let result = catch_unwind(AssertUnwindSafe(|| {
        with_env(raw_env, |env| {
            let packages = strings(env, packages)?;
            let labels = strings(env, labels)?;
            let bytes = longs(env, cache_bytes)?;
            if packages.len() != labels.len()
                || packages.len() != bytes.len()
                || bytes.iter().any(|value| *value < 0)
            {
                return Err(());
            }
            let rows = (0..packages.len())
                .map(|i| ForeignCacheEntry {
                    package_name: packages[i].clone(),
                    label: labels[i].clone(),
                    cache_bytes: bytes[i] as u64,
                })
                .collect::<Vec<_>>();
            registry()
                .update(handle as u64, |snapshot| {
                    snapshot.foreign_caches = match section_status {
                        0 => AnalysisSection::not_run(),
                        1 => AnalysisSection::complete(rows),
                        2 => AnalysisSection::partial(rows, failed_items as u64),
                        3 => AnalysisSection::permission_denied(),
                        4 => AnalysisSection::unsupported(),
                        _ => AnalysisSection::failed(Some(rows)),
                    };
                })
                .map_err(|_| ())?;
            Ok(())
        })
    }));
    match result {
        Ok(Ok(())) => 0,
        Ok(Err(())) => 1,
        Err(_) => 6,
    }
}

#[no_mangle]
pub extern "system" fn Java_io_github_bambi4k_oshootcleaner_RustNativeBridge_nativeAnalysisSnapshotSummary(
    raw_env: *mut c_void,
    _receiver: jobject,
    handle: jlong,
) -> jlongArray {
    if raw_env.is_null() || handle <= 0 {
        return std::ptr::null_mut();
    }
    let snapshot = match catch_unwind(|| registry().snapshot(handle as u64)) {
        Ok(Ok(value)) => value,
        _ => return std::ptr::null_mut(),
    };
    let values = [
        snapshot.generated_at_ms.min(jlong::MAX as u64) as jlong,
        snapshot.available_section_count() as jlong,
        if snapshot.is_fully_complete() { 1 } else { 0 },
        snapshot.record_count().min(jlong::MAX as u64) as jlong,
        if snapshot.permissions.has_all_files_access {
            1
        } else {
            0
        },
        if snapshot.permissions.has_usage_access {
            1
        } else {
            0
        },
    ];
    let Ok(env) = (unsafe { JNIEnv::from_raw(raw_env as *mut _) }) else {
        return std::ptr::null_mut();
    };
    let Ok(array) = env.new_long_array(values.len() as i32) else {
        return std::ptr::null_mut();
    };
    if env.set_long_array_region(&array, 0, &values).is_err() {
        return std::ptr::null_mut();
    }
    array.into_raw()
}

/// Transfers the renderer-neutral Analysis presentation model from one snapshot.
///
/// Wire format v1:
/// [version, generatedAtMs, allFilesAccess, usageAccess, availableSections,
///  fullyComplete, recordCount, sectionCount,
///  (kind, status, hasData, available, failedItems, recordCount) * sectionCount].
#[no_mangle]
pub extern "system" fn Java_io_github_bambi4k_oshootcleaner_RustNativeBridge_nativeProjectAnalysisPresentation(
    raw_env: *mut c_void,
    _receiver: jobject,
    handle: jlong,
) -> jlongArray {
    if raw_env.is_null() || handle <= 0 {
        return std::ptr::null_mut();
    }
    let model = match catch_unwind(AssertUnwindSafe(|| {
        registry().read(
            handle as u64,
            crate::analysis_presentation::project_analysis_snapshot,
        )
    })) {
        Ok(Ok(value)) => value,
        _ => return std::ptr::null_mut(),
    };

    let mut values = Vec::with_capacity(8 + model.sections.len() * 6);
    values.push(1);
    let Ok(generated_at_ms) = jlong::try_from(model.generated_at_ms) else {
        return std::ptr::null_mut();
    };
    let Ok(available_sections) = jlong::try_from(model.available_sections) else {
        return std::ptr::null_mut();
    };
    let Ok(record_count) = jlong::try_from(model.record_count) else {
        return std::ptr::null_mut();
    };
    values.extend_from_slice(&[
        generated_at_ms,
        if model.has_all_files_access { 1 } else { 0 },
        if model.has_usage_access { 1 } else { 0 },
        available_sections,
        if model.fully_complete { 1 } else { 0 },
        record_count,
        model.sections.len() as jlong,
    ]);

    for (index, section) in model.sections.iter().enumerate() {
        let status = match section.status {
            crate::analysis_presentation::AnalysisPresentationStatus::NotRun => 0,
            crate::analysis_presentation::AnalysisPresentationStatus::Complete => 1,
            crate::analysis_presentation::AnalysisPresentationStatus::Partial => 2,
            crate::analysis_presentation::AnalysisPresentationStatus::PermissionDenied => 3,
            crate::analysis_presentation::AnalysisPresentationStatus::Unsupported => 4,
            crate::analysis_presentation::AnalysisPresentationStatus::Failed => 5,
        };
        let Ok(failed_items) = jlong::try_from(section.failed_items) else {
            return std::ptr::null_mut();
        };
        let Ok(section_records) = jlong::try_from(section.record_count) else {
            return std::ptr::null_mut();
        };
        values.extend_from_slice(&[
            index as jlong,
            status,
            if section.has_data { 1 } else { 0 },
            if section.available { 1 } else { 0 },
            failed_items,
            section_records,
        ]);
    }

    let Ok(env) = (unsafe { JNIEnv::from_raw(raw_env as *mut _) }) else {
        return std::ptr::null_mut();
    };
    let Ok(array) = env.new_long_array(values.len() as i32) else {
        return std::ptr::null_mut();
    };
    if env.set_long_array_region(&array, 0, &values).is_err() {
        return std::ptr::null_mut();
    }
    array.into_raw()
}

/// Projects searchable Analysis lists from one registered snapshot.
///
/// Wire format:
/// [version, bigCount, bigIndices..., visibleBigCount, visibleBigIndices...,
///  duplicateGroupCount,
///  (groupIndex, fileCount, fileIndices...)..., visibleDuplicateGroupCount,
///  (groupIndex, visibleFileCount, visibleFileIndices...)..., cleanupGroupCount,
///  (groupIndex, deletionFileCount, deletionFileIndices...)..., duplicateGroupCount,
///  duplicateFileCount, duplicateWastedBytes, unusedCount, unusedIndices...,
///  visibleUnusedCount, visibleUnusedIndices..., foreignCount, foreignIndices...,
///  historyInsufficient, historyDays].
#[no_mangle]
pub extern "system" fn Java_io_github_bambi4k_oshootcleaner_RustNativeBridge_nativeProjectAnalysisLists(
    raw_env: *mut c_void,
    _receiver: jobject,
    handle: jlong,
    raw_query: JString,
    sort_mode: jint,
    now_ms: jlong,
) -> jlongArray {
    if raw_env.is_null() || handle <= 0 || now_ms < 0 {
        return std::ptr::null_mut();
    }
    let sort = match sort_mode {
        0 => AnalysisSort::SizeDesc,
        1 => AnalysisSort::SizeAsc,
        2 => AnalysisSort::Name,
        3 => AnalysisSort::Date,
        _ => return std::ptr::null_mut(),
    };
    let Ok(mut env) = (unsafe { JNIEnv::from_raw(raw_env as *mut _) }) else {
        return std::ptr::null_mut();
    };
    let Ok(query_value) = env.get_string(&raw_query) else {
        return std::ptr::null_mut();
    };
    let query = query_value.to_string_lossy().into_owned();
    let projection = match catch_unwind(AssertUnwindSafe(|| {
        registry().read(handle as u64, |snapshot| {
            project_analysis_lists(snapshot, &query, sort, now_ms as u64)
        })
    })) {
        Ok(Ok(value)) => value,
        _ => return std::ptr::null_mut(),
    };

    fn append_indices(values: &mut Vec<jlong>, indices: &[usize]) -> bool {
        let Ok(count) = jlong::try_from(indices.len()) else {
            return false;
        };
        values.push(count);
        for &index in indices {
            let Ok(value) = jlong::try_from(index) else {
                return false;
            };
            values.push(value);
        }
        true
    }

    let mut values = Vec::new();
    values.push(5); // adds duplicate cleanup candidate rows
    if !append_indices(&mut values, &projection.big_file_indices)
        || !append_indices(&mut values, &projection.visible_big_file_indices)
    {
        return std::ptr::null_mut();
    }
    let Ok(group_count) = jlong::try_from(projection.duplicate_groups.len()) else {
        return std::ptr::null_mut();
    };
    values.push(group_count);
    for group in &projection.duplicate_groups {
        let Ok(group_index) = jlong::try_from(group.group_index) else {
            return std::ptr::null_mut();
        };
        values.push(group_index);
        if !append_indices(&mut values, &group.file_indices) {
            return std::ptr::null_mut();
        }
    }
    let Ok(visible_duplicate_group_count) =
        jlong::try_from(projection.visible_duplicate_groups.len())
    else {
        return std::ptr::null_mut();
    };
    values.push(visible_duplicate_group_count);
    for group in &projection.visible_duplicate_groups {
        let Ok(group_index) = jlong::try_from(group.group_index) else {
            return std::ptr::null_mut();
        };
        values.push(group_index);
        if !append_indices(&mut values, &group.file_indices) {
            return std::ptr::null_mut();
        }
    }

    let Ok(cleanup_group_count) = jlong::try_from(projection.duplicate_deletion_groups.len())
    else {
        return std::ptr::null_mut();
    };
    values.push(cleanup_group_count);
    for group in &projection.duplicate_deletion_groups {
        let Ok(group_index) = jlong::try_from(group.group_index) else {
            return std::ptr::null_mut();
        };
        values.push(group_index);
        if !append_indices(&mut values, &group.file_indices) {
            return std::ptr::null_mut();
        }
    }

    let Ok(duplicate_group_count) = jlong::try_from(projection.duplicate_group_count) else {
        return std::ptr::null_mut();
    };
    let Ok(duplicate_file_count) = jlong::try_from(projection.duplicate_file_count) else {
        return std::ptr::null_mut();
    };
    values.push(duplicate_group_count);
    values.push(duplicate_file_count);
    values.push(projection.duplicate_wasted_bytes);

    if !append_indices(&mut values, &projection.unused_app_indices)
        || !append_indices(&mut values, &projection.visible_unused_app_indices)
        || !append_indices(&mut values, &projection.foreign_cache_indices)
    {
        return std::ptr::null_mut();
    }
    values.push(if projection.unused_history_insufficient {
        1
    } else {
        0
    });
    values.push(projection.unused_history_days_available as jlong);

    if values.len() > jint::MAX as usize {
        return std::ptr::null_mut();
    }
    let Ok(array) = env.new_long_array(values.len() as i32) else {
        return std::ptr::null_mut();
    };
    if env.set_long_array_region(&array, 0, &values).is_err() {
        return std::ptr::null_mut();
    }
    array.into_raw()
}

/// Applies the Analysis flow's post-deletion URI set to the registered snapshot.
///
/// The returned indices address the snapshot records as they existed before
/// the update, allowing Kotlin to retain its existing Android-facing objects.
#[no_mangle]
pub extern "system" fn Java_io_github_bambi4k_oshootcleaner_RustNativeBridge_nativePruneAnalysisSnapshot(
    raw_env: *mut c_void,
    _receiver: jobject,
    handle: jlong,
    raw_deleted_uris: jobjectArray,
) -> jlongArray {
    if raw_env.is_null() || handle <= 0 {
        return std::ptr::null_mut();
    }
    let Ok(mut env) = (unsafe { JNIEnv::from_raw(raw_env as *mut _) }) else {
        return std::ptr::null_mut();
    };
    let Ok(uris) = strings(&mut env, raw_deleted_uris) else {
        return std::ptr::null_mut();
    };
    let deleted_uris = uris.into_iter().collect::<HashSet<_>>();
    let projection = match catch_unwind(AssertUnwindSafe(|| {
        registry().update(handle as u64, |snapshot| {
            prune_analysis_snapshot(snapshot, &deleted_uris)
        })
    })) {
        Ok(Ok(value)) => value,
        _ => return std::ptr::null_mut(),
    };

    fn append_indices(values: &mut Vec<jlong>, indices: &[usize]) -> bool {
        let Ok(count) = jlong::try_from(indices.len()) else {
            return false;
        };
        values.push(count);
        for &index in indices {
            let Ok(value) = jlong::try_from(index) else {
                return false;
            };
            values.push(value);
        }
        true
    }

    let mut values = vec![1];
    if !append_indices(&mut values, &projection.big_file_indices) {
        return std::ptr::null_mut();
    }
    let Ok(group_count) = jlong::try_from(projection.duplicate_groups.len()) else {
        return std::ptr::null_mut();
    };
    values.push(group_count);
    for group in &projection.duplicate_groups {
        let Ok(group_index) = jlong::try_from(group.group_index) else {
            return std::ptr::null_mut();
        };
        values.push(group_index);
        if !append_indices(&mut values, &group.file_indices) {
            return std::ptr::null_mut();
        }
    }
    let Ok(record_count) = jlong::try_from(projection.record_count) else {
        return std::ptr::null_mut();
    };
    values.push(record_count);
    if values.len() > jint::MAX as usize {
        return std::ptr::null_mut();
    }
    let Ok(array) = env.new_long_array(values.len() as i32) else {
        return std::ptr::null_mut();
    };
    if env.set_long_array_region(&array, 0, &values).is_err() {
        return std::ptr::null_mut();
    }
    array.into_raw()
}

/// Serializes a complete owned snapshot into a versioned String[] wire format.
/// Tokens are length-delimited by the JVM array itself; string contents are
/// never split or escaped, so arbitrary paths and labels round-trip unchanged.
#[no_mangle]
pub extern "system" fn Java_io_github_bambi4k_oshootcleaner_RustNativeBridge_nativeReadAnalysisSnapshot(
    raw_env: *mut c_void,
    _receiver: jobject,
    handle: jlong,
) -> jobjectArray {
    if raw_env.is_null() || handle <= 0 {
        return std::ptr::null_mut();
    }
    let snapshot = match catch_unwind(|| registry().snapshot(handle as u64)) {
        Ok(Ok(value)) => value,
        _ => return std::ptr::null_mut(),
    };

    fn push<T: ToString>(tokens: &mut Vec<String>, value: T) {
        tokens.push(value.to_string());
    }
    fn section<T>(tokens: &mut Vec<String>, section: &AnalysisSection<T>) {
        match &section.status {
            crate::analysis_snapshot::SectionStatus::NotRun => {
                push(tokens, 0);
                push(tokens, 0);
                push(tokens, 0);
            }
            crate::analysis_snapshot::SectionStatus::Complete => {
                push(tokens, 1);
                push(tokens, 0);
                push(tokens, 1);
            }
            crate::analysis_snapshot::SectionStatus::Partial { failed_items } => {
                push(tokens, 2);
                push(tokens, *failed_items);
                push(tokens, 1);
            }
            crate::analysis_snapshot::SectionStatus::PermissionDenied => {
                push(tokens, 3);
                push(tokens, 0);
                push(tokens, 0);
            }
            crate::analysis_snapshot::SectionStatus::Unsupported => {
                push(tokens, 4);
                push(tokens, 0);
                push(tokens, 0);
            }
            crate::analysis_snapshot::SectionStatus::Failed => {
                push(tokens, 5);
                push(tokens, 0);
                push(tokens, if section.data.is_some() { 1 } else { 0 });
            }
        }
    }
    fn file(tokens: &mut Vec<String>, row: &AnalysisFile) {
        tokens.push(row.uri.clone());
        tokens.push(row.name.clone());
        tokens.push(row.path.clone());
        tokens.push(row.location.clone());
        push(tokens, row.size_bytes);
        push(tokens, if row.is_media { 1 } else { 0 });
        push(tokens, row.modified_time_ms);
    }

    let mut tokens = Vec::new();
    push(&mut tokens, 1); // wire version
    push(&mut tokens, snapshot.generated_at_ms);
    push(
        &mut tokens,
        if snapshot.permissions.has_all_files_access {
            1
        } else {
            0
        },
    );
    push(
        &mut tokens,
        if snapshot.permissions.has_usage_access {
            1
        } else {
            0
        },
    );

    section(&mut tokens, &snapshot.cache);
    if let Some(value) = &snapshot.cache.data {
        push(&mut tokens, value.app_cache_bytes);
        push(&mut tokens, value.app_cache_files);
        push(&mut tokens, value.external_cache_bytes);
        push(&mut tokens, value.external_cache_files);
    }
    section(&mut tokens, &snapshot.large_files);
    if let Some(rows) = &snapshot.large_files.data {
        push(&mut tokens, rows.len());
        for row in rows {
            file(&mut tokens, row);
        }
    }
    section(&mut tokens, &snapshot.downloads);
    if let Some(value) = &snapshot.downloads.data {
        push(&mut tokens, value.count);
        push(&mut tokens, value.total_bytes);
        push(&mut tokens, value.oldest_timestamp_ms);
    }
    section(&mut tokens, &snapshot.duplicates);
    if let Some(groups) = &snapshot.duplicates.data {
        push(&mut tokens, groups.len());
        for group in groups {
            tokens.push(group.hash.clone());
            push(&mut tokens, group.size_bytes);
            push(&mut tokens, group.wasted_bytes);
            push(&mut tokens, group.files.len());
            for row in &group.files {
                file(&mut tokens, row);
            }
        }
    }
    section(&mut tokens, &snapshot.unused_apps);
    if let Some(value) = &snapshot.unused_apps.data {
        push(&mut tokens, if value.insufficient_history { 1 } else { 0 });
        push(&mut tokens, value.days_of_history_available);
        push(&mut tokens, value.apps.len());
        for app in &value.apps {
            tokens.push(app.package_name.clone());
            tokens.push(app.label.clone());
            push(&mut tokens, app.last_used_ms);
        }
    }
    section(&mut tokens, &snapshot.foreign_caches);
    if let Some(rows) = &snapshot.foreign_caches.data {
        push(&mut tokens, rows.len());
        for row in rows {
            tokens.push(row.package_name.clone());
            tokens.push(row.label.clone());
            push(&mut tokens, row.cache_bytes);
        }
    }

    let Ok(mut env) = (unsafe { JNIEnv::from_raw(raw_env as *mut _) }) else {
        return std::ptr::null_mut();
    };
    let Ok(class) = env.find_class("java/lang/String") else {
        return std::ptr::null_mut();
    };
    let Ok(array) = env.new_object_array(tokens.len() as i32, class, JObject::null()) else {
        return std::ptr::null_mut();
    };
    for (index, token) in tokens.iter().enumerate() {
        let Ok(value) = env.new_string(token) else {
            return std::ptr::null_mut();
        };
        let raw_value = value.as_raw();
        if env
            .set_object_array_element(&array, index as i32, unsafe {
                JObject::from_raw(raw_value)
            })
            .is_err()
        {
            return std::ptr::null_mut();
        }
        if env
            .delete_local_ref(unsafe { JObject::from_raw(raw_value) })
            .is_err()
        {
            return std::ptr::null_mut();
        }
    }
    array.into_raw()
}
