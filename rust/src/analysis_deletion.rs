//! Post-deletion Analysis state projection.
//!
//! The snapshot remains the Rust-owned source of Analysis records. Android
//! owns URI deletion; this module applies the Analysis flow's post-deletion URI
//! set to the cached snapshot and returns indices into the pre-update records so
//! the Kotlin adapter can keep its existing Android-facing record instances.

use std::collections::HashSet;

use crate::analysis_data_snapshot::AnalysisDataSnapshot;

/// Surviving file indices for one duplicate group, relative to the group before
/// the deletion update.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AnalysisDeletionGroupRows {
    pub group_index: usize,
    pub file_indices: Vec<usize>,
}

/// Index mapping from the previous snapshot to its post-deletion state.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AnalysisDeletionProjection {
    pub big_file_indices: Vec<usize>,
    pub duplicate_groups: Vec<AnalysisDeletionGroupRows>,
    pub record_count: u64,
}

/// Removes deleted URIs from the cached Analysis snapshot.
///
/// The returned indices refer to the snapshot immediately before this call.
/// Duplicate groups with fewer than two remaining files are removed, matching
/// the existing Kotlin `pruneDeleted` behavior. All other section metadata and
/// records are left unchanged.
pub fn prune_analysis_snapshot(
    snapshot: &mut AnalysisDataSnapshot,
    deleted_uris: &HashSet<String>,
) -> AnalysisDeletionProjection {
    let big_file_indices = if let Some(files) = snapshot.large_files.data.as_mut() {
        let original = std::mem::take(files);
        let mut kept = Vec::with_capacity(original.len());
        let mut indices = Vec::with_capacity(original.len());
        for (index, file) in original.into_iter().enumerate() {
            if !deleted_uris.contains(&file.uri) {
                indices.push(index);
                kept.push(file);
            }
        }
        *files = kept;
        indices
    } else {
        Vec::new()
    };

    let mut duplicate_groups = Vec::new();
    if let Some(groups) = snapshot.duplicates.data.as_mut() {
        let original = std::mem::take(groups);
        let mut kept_groups = Vec::with_capacity(original.len());
        for (group_index, mut group) in original.into_iter().enumerate() {
            let original_files = std::mem::take(&mut group.files);
            let mut kept_files = Vec::with_capacity(original_files.len());
            let mut file_indices = Vec::with_capacity(original_files.len());
            for (file_index, file) in original_files.into_iter().enumerate() {
                if !deleted_uris.contains(&file.uri) {
                    file_indices.push(file_index);
                    kept_files.push(file);
                }
            }

            if kept_files.len() >= 2 {
                group.wasted_bytes = group.size_bytes.wrapping_mul((kept_files.len() - 1) as u64);
                group.files = kept_files;
                duplicate_groups.push(AnalysisDeletionGroupRows {
                    group_index,
                    file_indices,
                });
                kept_groups.push(group);
            }
        }
        *groups = kept_groups;
    }

    AnalysisDeletionProjection {
        big_file_indices,
        duplicate_groups,
        record_count: snapshot.record_count(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::analysis_data_snapshot::{AnalysisDuplicateGroup, AnalysisFile};
    use crate::analysis_snapshot::AnalysisSection;

    fn file(uri: &str, name: &str) -> AnalysisFile {
        AnalysisFile {
            uri: uri.into(),
            name: name.into(),
            path: format!("/storage/emulated/0/{name}"),
            size_bytes: 50,
            is_media: false,
            location: String::new(),
            modified_time_ms: 100,
        }
    }

    fn group(hash: &str, files: Vec<AnalysisFile>) -> AnalysisDuplicateGroup {
        AnalysisDuplicateGroup {
            hash: hash.into(),
            size_bytes: 50,
            wasted_bytes: 50 * files.len().saturating_sub(1) as u64,
            files,
        }
    }

    #[test]
    fn prunes_large_files_and_duplicate_groups_with_pre_update_indices() {
        let mut snapshot = AnalysisDataSnapshot::empty(100);
        snapshot.large_files = AnalysisSection::complete(vec![
            file("content://large/1", "one.bin"),
            file("content://large/2", "two.bin"),
            file("content://large/3", "three.bin"),
        ]);
        snapshot.duplicates = AnalysisSection::complete(vec![
            group(
                "keep-two",
                vec![
                    file("content://dup/a", "a.bin"),
                    file("content://dup/b", "b.bin"),
                    file("content://dup/c", "c.bin"),
                ],
            ),
            group(
                "drop-group",
                vec![
                    file("content://drop/a", "a.bin"),
                    file("content://drop/b", "b.bin"),
                ],
            ),
            group(
                "keep-original",
                vec![
                    file("content://original/a", "a.bin"),
                    file("content://original/b", "b.bin"),
                ],
            ),
        ]);
        let deleted = HashSet::from([
            "content://large/2".to_string(),
            "content://dup/b".to_string(),
            "content://dup/c".to_string(),
            "content://drop/a".to_string(),
            "content://drop/b".to_string(),
        ]);

        let projection = prune_analysis_snapshot(&mut snapshot, &deleted);

        assert_eq!(projection.big_file_indices, vec![0, 2]);
        assert_eq!(projection.record_count, 4);
        assert_eq!(
            projection.duplicate_groups,
            vec![AnalysisDeletionGroupRows {
                group_index: 2,
                file_indices: vec![0, 1],
            }]
        );
        let large_files = snapshot.large_files.data.as_ref().unwrap();
        assert_eq!(
            large_files
                .iter()
                .map(|file| file.uri.as_str())
                .collect::<Vec<_>>(),
            vec!["content://large/1", "content://large/3"]
        );
        let groups = snapshot.duplicates.data.as_ref().unwrap();
        assert_eq!(groups.len(), 1);
        assert_eq!(groups[0].hash, "keep-original");
        assert_eq!(groups[0].wasted_bytes, 50);
    }

    #[test]
    fn keeps_duplicate_group_with_two_remaining_files_and_recalculates_wasted_bytes() {
        let mut snapshot = AnalysisDataSnapshot::empty(200);
        snapshot.duplicates = AnalysisSection::complete(vec![group(
            "three-files",
            vec![
                file("content://dup/keeper", "keeper.bin"),
                file("content://dup/delete", "delete.bin"),
                file("content://dup/remaining", "remaining.bin"),
            ],
        )]);

        let projection = prune_analysis_snapshot(
            &mut snapshot,
            &HashSet::from(["content://dup/delete".to_string()]),
        );

        assert_eq!(
            projection.duplicate_groups,
            vec![AnalysisDeletionGroupRows {
                group_index: 0,
                file_indices: vec![0, 2],
            }]
        );
        let group = &snapshot.duplicates.data.as_ref().unwrap()[0];
        assert_eq!(group.files.len(), 2);
        assert_eq!(group.wasted_bytes, 50);
        assert_eq!(projection.record_count, 2);
    }

    #[test]
    fn empty_deleted_set_preserves_records_and_drops_preexisting_single_file_groups() {
        let mut snapshot = AnalysisDataSnapshot::empty(300);
        snapshot.large_files =
            AnalysisSection::complete(vec![file("content://large/1", "one.bin")]);
        snapshot.duplicates = AnalysisSection::complete(vec![
            group("single", vec![file("content://dup/one", "one.bin")]),
            group(
                "pair",
                vec![
                    file("content://dup/two", "two.bin"),
                    file("content://dup/three", "three.bin"),
                ],
            ),
        ]);

        let projection = prune_analysis_snapshot(&mut snapshot, &HashSet::new());

        assert_eq!(projection.big_file_indices, vec![0]);
        assert_eq!(
            projection.duplicate_groups,
            vec![AnalysisDeletionGroupRows {
                group_index: 1,
                file_indices: vec![0, 1],
            }]
        );
        assert_eq!(snapshot.duplicates.data.as_ref().unwrap().len(), 1);
        assert_eq!(projection.record_count, 3);
    }
}
