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
        let Ok(count) = jlong::try_from(indices.len()) else { return false; };
        values.push(count);
        for &index in indices {
            let Ok(value) = jlong::try_from(index) else { return false; };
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

    let Ok(cleanup_group_count) =
        jlong::try_from(projection.duplicate_deletion_groups.len())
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
    values.push(if projection.unused_history_insufficient { 1 } else { 0 });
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