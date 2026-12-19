//! Typed analysis snapshot assembly and per-section availability.
//!
//! Android adapters run platform queries and pass their results here. This
//! module keeps permission failures, unsupported APIs, partial scans and
//! successful empty scans distinguishable. It does not perform Android I/O.

use crate::analysis::UnusedAppResult;
use crate::foreign_cache::ForeignCacheEntry;
use crate::storage_scan::{CacheInfo, DownloadsInfo, MediaFileRecord};
use crate::verification::VerifiedDuplicateGroup;

/// Outcome of one independently acquired analysis section.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum SectionStatus {
    /// No scan was requested or no result has been supplied yet.
    NotRun,
    /// Enumeration completed, including a legitimate empty result.
    Complete,
    /// A result is available, but one or more items could not be queried.
    Partial { failed_items: u64 },
    /// A required user-granted permission is missing.
    PermissionDenied,
    /// The required Android API is unavailable on this OS version.
    Unsupported,
    /// The section failed. Data may contain a useful partial snapshot.
    Failed,
}

/// Data and availability for one section of the analysis.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AnalysisSection<T> {
    pub status: SectionStatus,
    pub data: Option<T>,
}

impl<T> AnalysisSection<T> {
    pub fn not_run() -> Self {
        Self {
            status: SectionStatus::NotRun,
            data: None,
        }
    }

    pub fn complete(data: T) -> Self {
        Self {
            status: SectionStatus::Complete,
            data: Some(data),
        }
    }

    pub fn partial(data: T, failed_items: u64) -> Self {
        Self {
            status: SectionStatus::Partial { failed_items },
            data: Some(data),
        }
    }

    pub fn permission_denied() -> Self {
        Self {
            status: SectionStatus::PermissionDenied,
            data: None,
        }
    }

    pub fn unsupported() -> Self {
        Self {
            status: SectionStatus::Unsupported,
            data: None,
        }
    }

    pub fn failed(partial_data: Option<T>) -> Self {
        Self {
            status: SectionStatus::Failed,
            data: partial_data,
        }
    }

    #[inline]
    pub fn is_available(&self) -> bool {
        matches!(
            &self.status,
            SectionStatus::Complete | SectionStatus::Partial { .. }
        )
    }
}

/// Results for all data sections shown by the Analysis screen.
///
/// Some(empty) with Complete means the scan succeeded and found nothing.
/// None with a non-success status means no valid result was produced.
/// Each section is independent so one denied permission does not erase
/// unrelated results.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AnalysisSnapshot {
    pub generated_at_ms: u64,
    pub cache: AnalysisSection<CacheInfo>,
    pub large_files: AnalysisSection<Vec<MediaFileRecord>>,
    pub downloads: AnalysisSection<DownloadsInfo>,
    pub duplicates: AnalysisSection<Vec<VerifiedDuplicateGroup>>,
    pub unused_apps: AnalysisSection<Vec<UnusedAppResult>>,
    pub foreign_caches: AnalysisSection<Vec<ForeignCacheEntry>>,
}

impl AnalysisSnapshot {
    pub fn empty(generated_at_ms: u64) -> Self {
        Self {
            generated_at_ms,
            cache: AnalysisSection::not_run(),
            large_files: AnalysisSection::not_run(),
            downloads: AnalysisSection::not_run(),
            duplicates: AnalysisSection::not_run(),
            unused_apps: AnalysisSection::not_run(),
            foreign_caches: AnalysisSection::not_run(),
        }
    }

    /// True only when every section has completed successfully.
    pub fn is_fully_complete(&self) -> bool {
        self.cache.status == SectionStatus::Complete
            && self.large_files.status == SectionStatus::Complete
            && self.downloads.status == SectionStatus::Complete
            && self.duplicates.status == SectionStatus::Complete
            && self.unused_apps.status == SectionStatus::Complete
            && self.foreign_caches.status == SectionStatus::Complete
    }

    /// Number of sections that returned usable data, including partial data.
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
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn successful_empty_scan_is_distinct_from_permission_denial() {
        let empty = AnalysisSection::complete(Vec::<MediaFileRecord>::new());
        let denied = AnalysisSection::<Vec<MediaFileRecord>>::permission_denied();

        assert_eq!(empty.status, SectionStatus::Complete);
        assert_eq!(empty.data, Some(Vec::new()));
        assert!(empty.is_available());
        assert_eq!(denied.status, SectionStatus::PermissionDenied);
        assert_eq!(denied.data, None);
        assert!(!denied.is_available());
    }

    #[test]
    fn partial_results_retain_data_and_failure_count() {
        let section = AnalysisSection::partial(vec![1, 2, 3], 4);
        assert_eq!(section.status, SectionStatus::Partial { failed_items: 4 });
        assert_eq!(section.data, Some(vec![1, 2, 3]));
        assert!(section.is_available());
    }

    #[test]
    fn failed_section_can_retain_partial_data() {
        let section = AnalysisSection::failed(Some(vec!["first".to_owned()]));
        assert_eq!(section.status, SectionStatus::Failed);
        assert_eq!(section.data, Some(vec!["first".to_owned()]));
        assert!(!section.is_available());
    }

    #[test]
    fn snapshot_tracks_independent_completion() {
        let mut snapshot = AnalysisSnapshot::empty(123);
        assert!(!snapshot.is_fully_complete());
        assert_eq!(snapshot.available_section_count(), 0);

        snapshot.cache = AnalysisSection::complete(CacheInfo::default());
        snapshot.large_files = AnalysisSection::complete(Vec::new());
        snapshot.downloads = AnalysisSection::complete(DownloadsInfo::default());
        snapshot.duplicates = AnalysisSection::complete(Vec::new());
        snapshot.unused_apps = AnalysisSection::permission_denied();
        snapshot.foreign_caches = AnalysisSection::unsupported();

        assert!(!snapshot.is_fully_complete());
        assert_eq!(snapshot.available_section_count(), 4);
    }

    #[test]
    fn all_complete_including_empty_sections_is_fully_complete() {
        let mut snapshot = AnalysisSnapshot::empty(456);
        snapshot.cache = AnalysisSection::complete(CacheInfo::default());
        snapshot.large_files = AnalysisSection::complete(Vec::new());
        snapshot.downloads = AnalysisSection::complete(DownloadsInfo::default());
        snapshot.duplicates = AnalysisSection::complete(Vec::new());
        snapshot.unused_apps = AnalysisSection::complete(Vec::new());
        snapshot.foreign_caches = AnalysisSection::complete(Vec::new());

        assert!(snapshot.is_fully_complete());
        assert_eq!(snapshot.available_section_count(), 6);
    }
}
