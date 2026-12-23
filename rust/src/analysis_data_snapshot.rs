//! App-facing, Rust-owned analysis result model.
//!
//! Android remains responsible for framework queries and URI access. The
//! adapter transfers completed values into this model; consumers can then read
//! one immutable snapshot without depending on Compose or Android classes.

use crate::analysis::UnusedAppResult;
use crate::analysis_snapshot::{AnalysisSection, SectionStatus};
use crate::foreign_cache::ForeignCacheEntry;
use crate::storage_scan::{CacheInfo, DownloadsInfo};

/// Android-independent representation of the fields currently exposed by
/// Kotlin's BigFile model. URI strings remain opaque platform identifiers.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AnalysisFile {
    pub uri: String,
    pub name: String,
    pub path: String,
    pub size_bytes: u64,
    pub is_media: bool,
    pub location: String,
    pub modified_time_ms: u64,
}

/// A verified group with its complete display records, not just transient
/// indices into the MediaStore enumeration that produced it.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AnalysisDuplicateGroup {
    pub hash: String,
    pub size_bytes: u64,
    pub wasted_bytes: u64,
    pub files: Vec<AnalysisFile>,
}

/// Retains the metadata currently carried alongside Kotlin's unused-app list.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct UnusedAppsData {
    pub apps: Vec<UnusedAppResult>,
    pub insufficient_history: bool,
    pub days_of_history_available: u32,
}

/// Permission state is snapshot metadata, independent of section availability.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct AnalysisPermissions {
    pub has_all_files_access: bool,
    pub has_usage_access: bool,
}

/// Complete app-facing analysis data owned by Rust.
///
/// This is deliberately separate from the pipeline-oriented AnalysisSnapshot:
/// the pipeline snapshot stores intermediate index-based verification results,
/// while this type stores the exact records required by the Analysis screen.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AnalysisDataSnapshot {
    pub generated_at_ms: u64,
    pub permissions: AnalysisPermissions,
    pub cache: AnalysisSection<CacheInfo>,
    pub large_files: AnalysisSection<Vec<AnalysisFile>>,
    pub downloads: AnalysisSection<DownloadsInfo>,
    pub duplicates: AnalysisSection<Vec<AnalysisDuplicateGroup>>,
    pub unused_apps: AnalysisSection<UnusedAppsData>,
    pub foreign_caches: AnalysisSection<Vec<ForeignCacheEntry>>,
}

impl AnalysisDataSnapshot {
    pub fn empty(generated_at_ms: u64) -> Self {
        Self {
            generated_at_ms,
            permissions: AnalysisPermissions::default(),
            cache: AnalysisSection::not_run(),
            large_files: AnalysisSection::not_run(),
            downloads: AnalysisSection::not_run(),
            duplicates: AnalysisSection::not_run(),
            unused_apps: AnalysisSection::not_run(),
            foreign_caches: AnalysisSection::not_run(),
        }
    }

    /// True only when all six sections completed without partial failures.
    pub fn is_fully_complete(&self) -> bool {
        self.cache.status == SectionStatus::Complete
            && self.large_files.status == SectionStatus::Complete
            && self.downloads.status == SectionStatus::Complete
            && self.duplicates.status == SectionStatus::Complete
            && self.unused_apps.status == SectionStatus::Complete
            && self.foreign_caches.status == SectionStatus::Complete
    }

    /// Number of sections with usable data, including partial results.
    pub fn available_section_count(&self) -> usize {
        [
            self.cache.is_available(),
            self.large_files.is_available(),
            self.downloads.is_available(),
            self.duplicates.is_available(),
            self.unused_apps.is_available(),
            self.foreign_caches.is_available(),
        ]
        .into_iter()
        .filter(|available| *available)
        .count()
    }

    /// Number of displayable records across the six sections.
    pub fn record_count(&self) -> u64 {
        let large_files = self
            .large_files
            .data
            .as_ref()
            .map_or(0, |rows| rows.len() as u64);
        let duplicates = self.duplicates.data.as_ref().map_or(0, |groups| {
            groups.iter().fold(0u64, |total, group| {
                total.saturating_add(group.files.len() as u64)
            })
        });
        let unused_apps = self
            .unused_apps
            .data
            .as_ref()
            .map_or(0, |data| data.apps.len() as u64);
        let foreign_caches = self
            .foreign_caches
            .data
            .as_ref()
            .map_or(0, |rows| rows.len() as u64);

        large_files
            .saturating_add(duplicates)
            .saturating_add(unused_apps)
            .saturating_add(foreign_caches)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_snapshot_distinguishes_not_run_from_successful_empty_results() {
        let mut snapshot = AnalysisDataSnapshot::empty(123);
        assert_eq!(snapshot.available_section_count(), 0);
        assert!(!snapshot.is_fully_complete());
        assert_eq!(snapshot.record_count(), 0);

        snapshot.large_files = AnalysisSection::complete(Vec::new());
        snapshot.duplicates = AnalysisSection::complete(Vec::new());
        assert_eq!(snapshot.available_section_count(), 2);
        assert!(!snapshot.is_fully_complete());
    }

    #[test]
    fn partial_sections_remain_available_without_becoming_fully_complete() {
        let mut snapshot = AnalysisDataSnapshot::empty(456);
        snapshot.cache = AnalysisSection::complete(CacheInfo::default());
        snapshot.large_files = AnalysisSection::partial(Vec::new(), 2);
        snapshot.downloads = AnalysisSection::complete(DownloadsInfo::default());
        snapshot.duplicates = AnalysisSection::permission_denied();
        snapshot.unused_apps = AnalysisSection::unsupported();
        snapshot.foreign_caches = AnalysisSection::complete(Vec::new());

        assert_eq!(snapshot.available_section_count(), 4);
        assert!(!snapshot.is_fully_complete());
    }

    #[test]
    fn failed_unused_app_section_without_data_is_not_available() {
        let mut snapshot = AnalysisDataSnapshot::empty(321);
        snapshot.unused_apps = AnalysisSection::failed(None);

        assert_eq!(snapshot.available_section_count(), 0);
        assert!(!snapshot.is_fully_complete());
        assert_eq!(snapshot.record_count(), 0);
    }

    #[test]
    fn failed_duplicate_section_without_data_is_not_available() {
        let mut snapshot = AnalysisDataSnapshot::empty(654);
        snapshot.duplicates = AnalysisSection::failed(None);

        assert_eq!(snapshot.available_section_count(), 0);
        assert!(!snapshot.is_fully_complete());
        assert_eq!(snapshot.record_count(), 0);
    }

    #[test]
    fn partial_duplicate_section_remains_available() {
        let mut snapshot = AnalysisDataSnapshot::empty(987);
        snapshot.duplicates = AnalysisSection::partial(Vec::new(), 3);

        assert_eq!(snapshot.available_section_count(), 1);
        assert!(!snapshot.is_fully_complete());
        assert_eq!(snapshot.record_count(), 0);
    }

    #[test]
    fn full_snapshot_counts_records_without_counting_group_containers() {
        let file = AnalysisFile {
            uri: "content://media/external/file/1".into(),
            name: "photo.jpg".into(),
            path: "content://media/external/file/1".into(),
            size_bytes: 4096,
            is_media: true,
            location: "/sdcard/DCIM/".into(),
            modified_time_ms: 100,
        };
        let duplicate = AnalysisDuplicateGroup {
            hash: "fp:4096|photo|jpg".into(),
            size_bytes: 4096,
            wasted_bytes: 4096,
            files: vec![file.clone(), file.clone()],
        };

        let mut snapshot = AnalysisDataSnapshot::empty(789);
        snapshot.cache = AnalysisSection::complete(CacheInfo::default());
        snapshot.large_files = AnalysisSection::complete(vec![file]);
        snapshot.downloads = AnalysisSection::complete(DownloadsInfo::default());
        snapshot.duplicates = AnalysisSection::complete(vec![duplicate]);
        snapshot.unused_apps = AnalysisSection::complete(UnusedAppsData {
            apps: vec![UnusedAppResult {
                package_name: "example.app".into(),
                label: "Example".into(),
                last_used_ms: 100,
            }],
            insufficient_history: false,
            days_of_history_available: 365,
        });
        snapshot.foreign_caches = AnalysisSection::complete(Vec::new());
        snapshot.permissions = AnalysisPermissions {
            has_all_files_access: true,
            has_usage_access: true,
        };

        assert!(snapshot.is_fully_complete());
        assert_eq!(snapshot.available_section_count(), 6);
        assert_eq!(snapshot.record_count(), 4);
        assert!(snapshot.permissions.has_all_files_access);
        assert!(snapshot.permissions.has_usage_access);
    }
}
