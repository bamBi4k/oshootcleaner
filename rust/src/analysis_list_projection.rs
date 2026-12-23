//! Renderer-neutral list projection matching the current AnalysisTab filtering rules.
//!
//! The projection stores indices into a registered AnalysisDataSnapshot instead
//! of cloning records. Android/Compose remains responsible for rendering and
//! platform actions. Ordering and visibility limits mirror AnalysisTab.kt.

use crate::analysis_data_snapshot::AnalysisDataSnapshot;
use crate::sorting::AnalysisSort;

/// Visible duplicate-group rows refer back to the snapshot and preserve the
/// first sanitized file as the keeper, even when it does not match the query.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DuplicateGroupRows {
    pub group_index: usize,
    pub file_indices: Vec<usize>,
}

/// Indices and UI visibility metadata derived from one registered snapshot.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AnalysisListProjection {
    /// Complete search-filtered and sorted large-file indices.
    pub big_file_indices: Vec<usize>,
    /// First visible rows after applying the AnalysisTab display cap.
    pub visible_big_file_indices: Vec<usize>,
    /// Complete search-filtered/sorted duplicate groups for summaries and cleanup.
    pub duplicate_groups: Vec<DuplicateGroupRows>,
    /// First visible groups with each group's file indices capped for rendering.
    pub visible_duplicate_groups: Vec<DuplicateGroupRows>,
    /// Per-group duplicate files after the keeper, for the confirmed cleanup action.
    pub duplicate_deletion_groups: Vec<DuplicateGroupRows>,
    /// Aggregates over every search-matched duplicate group, before row caps.
    pub duplicate_group_count: usize,
    pub duplicate_file_count: usize,
    pub duplicate_wasted_bytes: i64,
    /// All search-matched unused apps after the selected sort, before age filtering.
    pub unused_app_indices: Vec<usize>,
    /// Apps passing the 60-day rule, capped at the current 15 visible rows.
    pub visible_unused_app_indices: Vec<usize>,
    pub foreign_cache_indices: Vec<usize>,
    pub unused_history_insufficient: bool,
    pub unused_history_days_available: u32,
}

pub const BIG_FILE_VISIBLE_LIMIT: usize = 30;
pub const DUPLICATE_GROUP_VISIBLE_LIMIT: usize = 10;
pub const DUPLICATE_FILES_VISIBLE_PER_GROUP: usize = 4;
pub const UNUSED_APP_VISIBLE_LIMIT: usize = 15;
const UNUSED_APP_AGE_DAYS: u64 = 60;
const DAY_MS: u64 = 24 * 60 * 60 * 1000;

/// Builds the same searchable/sorted lists and visible row limits as AnalysisTab.
///
/// The caller supplies one captured `now_ms` so age filtering is deterministic
/// across a complete projection and straightforward to test.
pub fn project_analysis_lists(
    snapshot: &AnalysisDataSnapshot,
    query: &str,
    sort: AnalysisSort,
    now_ms: u64,
) -> AnalysisListProjection {
    let normalized_query = query.to_lowercase();
    let matches = |value: &str| {
        normalized_query.trim().is_empty() || value.to_lowercase().contains(&normalized_query)
    };
    let matches_app = |label: &str, package_name: &str| {
        normalized_query.trim().is_empty()
            || label.to_lowercase().contains(&normalized_query)
            || package_name.to_lowercase().contains(&normalized_query)
    };

    let mut big_file_indices = snapshot
        .large_files
        .data
        .as_ref()
        .map(|files| {
            files
                .iter()
                .enumerate()
                .filter(|(_, file)| matches(&file.name))
                .map(|(index, _)| index)
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    if let Some(files) = snapshot.large_files.data.as_ref() {
        match sort {
            AnalysisSort::SizeDesc => {
                big_file_indices.sort_by_key(|&i| std::cmp::Reverse(files[i].size_bytes))
            }
            AnalysisSort::SizeAsc => big_file_indices.sort_by_key(|&i| files[i].size_bytes),
            AnalysisSort::Name => big_file_indices.sort_by_key(|&i| files[i].name.to_lowercase()),
            AnalysisSort::Date => {}
        }
    }

    let visible_big_file_indices = big_file_indices
        .iter()
        .copied()
        .take(BIG_FILE_VISIBLE_LIMIT)
        .collect();

    let mut duplicate_groups = snapshot
        .duplicates
        .data
        .as_ref()
        .map(|groups| {
            groups
                .iter()
                .enumerate()
                .filter_map(|(group_index, group)| {
                    let mut seen_uris = std::collections::HashSet::new();
                    let sanitized = group
                        .files
                        .iter()
                        .enumerate()
                        .filter(|(_, file)| {
                            file.size_bytes > 0 && seen_uris.insert(file.uri.as_str())
                        })
                        .map(|(index, _)| index)
                        .collect::<Vec<_>>();
                    if sanitized.len() < 2 {
                        return None;
                    }

                    let keeper = sanitized[0];
                    let visible_files = if normalized_query.trim().is_empty() {
                        sanitized
                    } else {
                        let mut matching = sanitized
                            .iter()
                            .copied()
                            .filter(|&index| matches(&group.files[index].name))
                            .collect::<Vec<_>>();
                        if !matching.contains(&keeper) {
                            matching.insert(0, keeper);
                        }
                        matching
                    };
                    if visible_files.len() < 2 {
                        return None;
                    }
                    Some(DuplicateGroupRows {
                        group_index,
                        file_indices: visible_files,
                    })
                })
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();

    if let Some(groups) = snapshot.duplicates.data.as_ref() {
        // Kotlin computes DuplicateGroup.wastedBytes from the files remaining
        // after sanitization and search, rather than using the acquisition-time
        // group total. Preserve that behavior for both filtered and full lists.
        let wasted_bytes = |row: &DuplicateGroupRows| {
            (groups[row.group_index].size_bytes as i64)
                .wrapping_mul(row.file_indices.len().saturating_sub(1) as i64)
        };
        match sort {
            AnalysisSort::SizeDesc => {
                duplicate_groups.sort_by_key(|row| std::cmp::Reverse(wasted_bytes(row)))
            }
            AnalysisSort::SizeAsc => duplicate_groups.sort_by_key(wasted_bytes),
            AnalysisSort::Name => duplicate_groups.sort_by_key(|row| {
                row.file_indices
                    .first()
                    .map(|&index| groups[row.group_index].files[index].name.to_lowercase())
                    .unwrap_or_default()
            }),
            AnalysisSort::Date => {}
        }
    }

    let visible_duplicate_groups = duplicate_groups
        .iter()
        .take(DUPLICATE_GROUP_VISIBLE_LIMIT)
        .map(|row| DuplicateGroupRows {
            group_index: row.group_index,
            file_indices: row
                .file_indices
                .iter()
                .copied()
                .take(DUPLICATE_FILES_VISIBLE_PER_GROUP)
                .collect(),
        })
        .collect();

    // Cleanup candidates are every file after the first sanitized keeper in
    // each complete filtered group. This is intentionally independent of the
    // visible group/file caps above.
    let duplicate_deletion_groups = duplicate_groups
        .iter()
        .map(|row| DuplicateGroupRows {
            group_index: row.group_index,
            file_indices: row.file_indices.iter().copied().skip(1).collect(),
        })
        .filter(|row| !row.file_indices.is_empty())
        .collect();

    // Match AnalysisTab's summary over the complete filtered group list,
    // not the ten-group/four-file visible row caps. Kotlin Long arithmetic
    // wraps on overflow, so use explicit wrapping operations here as well.
    let duplicate_group_count = duplicate_groups.len();
    let duplicate_file_count = duplicate_groups
        .iter()
        .map(|row| row.file_indices.len().saturating_sub(1))
        .sum();
    let duplicate_wasted_bytes = snapshot
        .duplicates
        .data
        .as_ref()
        .map(|groups| {
            duplicate_groups.iter().fold(0i64, |total, row| {
                let group_wasted = (groups[row.group_index].size_bytes as i64)
                    .wrapping_mul(row.file_indices.len().saturating_sub(1) as i64);
                total.wrapping_add(group_wasted)
            })
        })
        .unwrap_or(0);

    let mut unused_app_indices = snapshot
        .unused_apps
        .data
        .as_ref()
        .map(|data| {
            data.apps
                .iter()
                .enumerate()
                .filter(|(_, app)| matches_app(&app.label, &app.package_name))
                .map(|(index, _)| index)
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    if let Some(data) = snapshot.unused_apps.data.as_ref() {
        match sort {
            AnalysisSort::SizeDesc | AnalysisSort::Date => {
                unused_app_indices.sort_by_key(|&i| data.apps[i].last_used_ms)
            }
            AnalysisSort::SizeAsc => {
                unused_app_indices.sort_by_key(|&i| std::cmp::Reverse(data.apps[i].last_used_ms))
            }
            AnalysisSort::Name => {
                unused_app_indices.sort_by_key(|&i| data.apps[i].label.to_lowercase())
            }
        }
    }
    let cutoff = now_ms.saturating_sub(UNUSED_APP_AGE_DAYS.saturating_mul(DAY_MS));
    let visible_unused_app_indices = if let Some(data) = snapshot.unused_apps.data.as_ref() {
        if data.insufficient_history {
            Vec::new()
        } else {
            unused_app_indices
                .iter()
                .copied()
                .filter(|&i| {
                    let last_used = data.apps[i].last_used_ms;
                    last_used > 0 && last_used < cutoff
                })
                .take(UNUSED_APP_VISIBLE_LIMIT)
                .collect()
        }
    } else {
        Vec::new()
    };

    let foreign_cache_indices = snapshot
        .foreign_caches
        .data
        .as_ref()
        .map(|rows| {
            rows.iter()
                .enumerate()
                .filter(|(_, row)| matches_app(&row.label, &row.package_name))
                .map(|(index, _)| index)
                .collect()
        })
        .unwrap_or_default();

    let (unused_history_insufficient, unused_history_days_available) = snapshot
        .unused_apps
        .data
        .as_ref()
        .map(|data| (data.insufficient_history, data.days_of_history_available))
        .unwrap_or((false, 0));

    AnalysisListProjection {
        big_file_indices,
        visible_big_file_indices,
        duplicate_groups,
        visible_duplicate_groups,
        duplicate_deletion_groups,
        duplicate_group_count,
        duplicate_file_count,
        duplicate_wasted_bytes,
        unused_app_indices,
        visible_unused_app_indices,
        foreign_cache_indices,
        unused_history_insufficient,
        unused_history_days_available,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::analysis::UnusedAppResult;
    use crate::analysis_data_snapshot::{AnalysisDuplicateGroup, AnalysisFile, UnusedAppsData};
    use crate::analysis_snapshot::AnalysisSection;
    use crate::foreign_cache::ForeignCacheEntry;

    fn file(uri: &str, name: &str, size_bytes: u64) -> AnalysisFile {
        AnalysisFile {
            uri: uri.into(),
            name: name.into(),
            path: format!("/{name}"),
            size_bytes,
            is_media: true,
            location: "/".into(),
            modified_time_ms: 1,
        }
    }

    fn snapshot_with_lists() -> AnalysisDataSnapshot {
        let now = 1_800_000_000_000u64;
        let old = now - 90 * DAY_MS;
        let mut snapshot = AnalysisDataSnapshot::empty(now);
        snapshot.large_files = AnalysisSection::complete(vec![
            file("big-a", "zeta.jpg", 100),
            file("big-b", "Alpha.jpg", 300),
            file("big-c", "beta.jpg", 200),
        ]);
        snapshot.duplicates = AnalysisSection::complete(vec![
            AnalysisDuplicateGroup {
                hash: "group-a".into(),
                size_bytes: 10,
                wasted_bytes: 10,
                files: vec![
                    file("keeper", "keeper.jpg", 10),
                    file("match", "match.jpg", 10),
                    file("match", "duplicate-uri.jpg", 10),
                    file("zero", "zero.jpg", 0),
                    file("third", "third.jpg", 10),
                ],
            },
            AnalysisDuplicateGroup {
                hash: "group-b".into(),
                size_bytes: 20,
                wasted_bytes: 20,
                files: vec![
                    file("b1", "other.jpg", 20),
                    file("b2", "other-copy.jpg", 20),
                ],
            },
            AnalysisDuplicateGroup {
                hash: "group-c".into(),
                size_bytes: 8,
                wasted_bytes: 16,
                files: vec![
                    file("c1", "keeper-c.jpg", 8),
                    file("c2", "match-c1.jpg", 8),
                    file("c3", "match-c2.jpg", 8),
                ],
            },
        ]);
        snapshot.unused_apps = AnalysisSection::complete(UnusedAppsData {
            apps: vec![
                UnusedAppResult {
                    package_name: "z.app".into(),
                    label: "Zed".into(),
                    last_used_ms: old,
                },
                UnusedAppResult {
                    package_name: "a.app".into(),
                    label: "Alpha".into(),
                    last_used_ms: old - DAY_MS,
                },
                UnusedAppResult {
                    package_name: "recent.app".into(),
                    label: "Recent".into(),
                    last_used_ms: now - 2 * DAY_MS,
                },
                UnusedAppResult {
                    package_name: "never.app".into(),
                    label: "Never".into(),
                    last_used_ms: 0,
                },
            ],
            insufficient_history: false,
            days_of_history_available: 365,
        });
        snapshot.foreign_caches = AnalysisSection::complete(vec![
            ForeignCacheEntry {
                package_name: "org.example.target".into(),
                label: "Other".into(),
                cache_bytes: 1,
            },
            ForeignCacheEntry {
                package_name: "org.example.no".into(),
                label: "No match".into(),
                cache_bytes: 1,
            },
        ]);
        snapshot
    }

    #[test]
    fn search_sorting_and_unused_age_filter_match_analysis_tab() {
        let snapshot = snapshot_with_lists();
        let now = snapshot.generated_at_ms;
        let projection = project_analysis_lists(&snapshot, "ALPHA", AnalysisSort::Name, now);
        assert_eq!(projection.big_file_indices, vec![1]);
        assert!(projection.duplicate_groups.is_empty());
        assert_eq!(projection.unused_app_indices, vec![1]);
        assert_eq!(projection.visible_unused_app_indices, vec![1]);
        assert!(projection.foreign_cache_indices.is_empty());

        let all = project_analysis_lists(&snapshot, "", AnalysisSort::SizeDesc, now);
        assert_eq!(all.big_file_indices, vec![1, 2, 0]);
        assert_eq!(all.visible_big_file_indices, vec![1, 2, 0]);
        assert_eq!(all.unused_app_indices, vec![3, 1, 0, 2]);
        assert_eq!(all.visible_unused_app_indices, vec![1, 0]);
        assert_eq!(all.foreign_cache_indices, vec![0, 1]);
    }

    #[test]
    fn duplicate_sanitization_preserves_keeper_during_search() {
        let snapshot = snapshot_with_lists();
        let projection = project_analysis_lists(
            &snapshot,
            "match",
            AnalysisSort::SizeDesc,
            snapshot.generated_at_ms,
        );
        assert_eq!(projection.duplicate_groups.len(), 2);
        // Query-filtered wasted bytes are recomputed from keeper + matches:
        // group C (8 * 2 = 16) sorts before group A (10 * 1 = 10).
        assert_eq!(projection.duplicate_groups[0].group_index, 2);
        assert_eq!(projection.duplicate_groups[0].file_indices, vec![0, 1, 2]);
        assert_eq!(projection.duplicate_groups[1].group_index, 0);
        assert_eq!(projection.duplicate_groups[1].file_indices, vec![0, 1]);
        assert_eq!(projection.duplicate_group_count, 2);
        assert_eq!(projection.duplicate_file_count, 3);
        assert_eq!(projection.duplicate_wasted_bytes, 26);
        assert_eq!(
            projection.duplicate_deletion_groups,
            vec![
                DuplicateGroupRows {
                    group_index: 2,
                    file_indices: vec![1, 2]
                },
                DuplicateGroupRows {
                    group_index: 0,
                    file_indices: vec![1]
                },
            ]
        );

        let all = project_analysis_lists(
            &snapshot,
            "",
            AnalysisSort::SizeDesc,
            snapshot.generated_at_ms,
        );
        assert_eq!(all.duplicate_groups[0].group_index, 0);
        assert_eq!(all.duplicate_groups[1].group_index, 1);
        assert_eq!(all.duplicate_groups[2].group_index, 2);
        assert_eq!(all.duplicate_groups[0].file_indices, vec![0, 1, 4]);
        assert_eq!(all.duplicate_group_count, 3);
        assert_eq!(all.duplicate_file_count, 5);
        assert_eq!(all.duplicate_wasted_bytes, 56);
        assert_eq!(
            all.duplicate_deletion_groups,
            vec![
                DuplicateGroupRows {
                    group_index: 0,
                    file_indices: vec![1, 4]
                },
                DuplicateGroupRows {
                    group_index: 1,
                    file_indices: vec![1]
                },
                DuplicateGroupRows {
                    group_index: 2,
                    file_indices: vec![1, 2]
                },
            ]
        );
    }

    #[test]
    fn duplicate_visible_rows_are_capped_without_truncating_cleanup_groups() {
        let now = 1_800_000_000_000u64;
        let mut snapshot = AnalysisDataSnapshot::empty(now);
        snapshot.duplicates = AnalysisSection::complete(
            (0..DUPLICATE_GROUP_VISIBLE_LIMIT + 3)
                .map(|group_index| AnalysisDuplicateGroup {
                    hash: format!("group-{group_index}"),
                    size_bytes: 100 + group_index as u64,
                    wasted_bytes: 0,
                    files: (0..DUPLICATE_FILES_VISIBLE_PER_GROUP + 2)
                        .map(|file_index| {
                            file(
                                &format!("uri-{group_index}-{file_index}"),
                                &format!("group-{group_index}-file-{file_index}.jpg"),
                                100 + group_index as u64,
                            )
                        })
                        .collect(),
                })
                .collect(),
        );

        let projection = project_analysis_lists(&snapshot, "", AnalysisSort::Date, now);
        assert_eq!(
            projection.duplicate_groups.len(),
            DUPLICATE_GROUP_VISIBLE_LIMIT + 3
        );
        assert_eq!(
            projection.duplicate_group_count,
            DUPLICATE_GROUP_VISIBLE_LIMIT + 3
        );
        assert_eq!(
            projection.duplicate_file_count,
            (DUPLICATE_GROUP_VISIBLE_LIMIT + 3) * (DUPLICATE_FILES_VISIBLE_PER_GROUP + 1),
        );
        assert_eq!(
            projection.visible_duplicate_groups.len(),
            DUPLICATE_GROUP_VISIBLE_LIMIT
        );
        assert!(projection
            .visible_duplicate_groups
            .iter()
            .all(|row| { row.file_indices.len() == DUPLICATE_FILES_VISIBLE_PER_GROUP }));
        for (visible_row, full_row) in projection
            .visible_duplicate_groups
            .iter()
            .zip(projection.duplicate_groups.iter())
        {
            assert_eq!(visible_row.group_index, full_row.group_index);
            assert_eq!(
                visible_row.file_indices,
                full_row.file_indices[..DUPLICATE_FILES_VISIBLE_PER_GROUP],
            );
        }
        assert_eq!(
            projection
                .visible_duplicate_groups
                .iter()
                .map(|row| row.group_index)
                .collect::<Vec<_>>(),
            (0..DUPLICATE_GROUP_VISIBLE_LIMIT).collect::<Vec<_>>(),
        );
    }

    #[test]
    fn large_file_visible_indices_are_capped_without_truncating_full_results() {
        let now = 1_800_000_000_000u64;
        let mut snapshot = AnalysisDataSnapshot::empty(now);
        snapshot.large_files = AnalysisSection::complete(
            (0..BIG_FILE_VISIBLE_LIMIT + 7)
                .map(|index| {
                    file(
                        &format!("big-{index}"),
                        &format!("file-{index:02}.jpg"),
                        index as u64 + 1,
                    )
                })
                .collect(),
        );

        let projection = project_analysis_lists(&snapshot, "", AnalysisSort::SizeDesc, now);
        assert_eq!(
            projection.big_file_indices.len(),
            BIG_FILE_VISIBLE_LIMIT + 7
        );
        assert_eq!(
            projection.visible_big_file_indices.len(),
            BIG_FILE_VISIBLE_LIMIT
        );
        assert_eq!(
            projection.visible_big_file_indices,
            projection.big_file_indices[..BIG_FILE_VISIBLE_LIMIT],
        );
    }

    #[test]
    fn limits_and_history_metadata_are_explicit() {
        let mut snapshot = snapshot_with_lists();
        let data = snapshot.unused_apps.data.as_mut().unwrap();
        data.insufficient_history = true;
        data.days_of_history_available = 12;
        let projection =
            project_analysis_lists(&snapshot, "", AnalysisSort::Date, snapshot.generated_at_ms);
        assert_eq!(projection.unused_app_indices.len(), 4);
        assert!(projection.visible_unused_app_indices.is_empty());
        assert!(projection.unused_history_insufficient);
        assert_eq!(projection.unused_history_days_available, 12);
    }
}
