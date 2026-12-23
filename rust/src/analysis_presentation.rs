//! Compose-independent projection of an owned Analysis data snapshot.
//!
//! This module contains presentation metadata only. It does not format strings,
//! access Android APIs, or depend on a particular UI renderer. The ordered
//! section descriptors are suitable for Kotlin/Compose today and a future
//! renderer without changing the domain snapshot.

use crate::analysis_data_snapshot::AnalysisDataSnapshot;
use crate::analysis_snapshot::{AnalysisSection, SectionStatus};

/// Stable snapshot-contract order for the six Analysis section identities.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AnalysisSectionKind {
    OwnCache,
    LargeFiles,
    Downloads,
    Duplicates,
    UnusedApps,
    ForeignCaches,
}

/// Renderer-neutral representation of an acquisition outcome.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AnalysisPresentationStatus {
    NotRun,
    Complete,
    Partial,
    PermissionDenied,
    Unsupported,
    Failed,
}

/// Status and record metadata for one Analysis section.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct AnalysisSectionPresentation {
    pub kind: AnalysisSectionKind,
    pub status: AnalysisPresentationStatus,
    /// Whether the source section contains a value, including failed partial data.
    pub has_data: bool,
    /// Whether the section completed or has usable partial results.
    pub available: bool,
    /// Non-zero only for a Partial acquisition outcome.
    pub failed_items: u64,
    /// Number of list records represented by this section. Aggregate tiles use zero.
    pub record_count: u64,
}

/// Immutable, deterministic presentation projection of the Analysis snapshot.
///
/// The projection deliberately contains no Android, JNI, or Compose types.
/// Section order is fixed and independent of acquisition completion order.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AnalysisPresentationModel {
    pub generated_at_ms: u64,
    pub has_all_files_access: bool,
    pub has_usage_access: bool,
    pub sections: Vec<AnalysisSectionPresentation>,
    pub available_sections: usize,
    pub fully_complete: bool,
    pub record_count: u64,
}

fn presentation_status(status: &SectionStatus) -> AnalysisPresentationStatus {
    match status {
        SectionStatus::NotRun => AnalysisPresentationStatus::NotRun,
        SectionStatus::Complete => AnalysisPresentationStatus::Complete,
        SectionStatus::Partial { .. } => AnalysisPresentationStatus::Partial,
        SectionStatus::PermissionDenied => AnalysisPresentationStatus::PermissionDenied,
        SectionStatus::Unsupported => AnalysisPresentationStatus::Unsupported,
        SectionStatus::Failed => AnalysisPresentationStatus::Failed,
    }
}

fn section_presentation<T>(
    kind: AnalysisSectionKind,
    section: &AnalysisSection<T>,
    record_count: u64,
) -> AnalysisSectionPresentation {
    let failed_items = match &section.status {
        SectionStatus::Partial { failed_items } => *failed_items,
        _ => 0,
    };
    AnalysisSectionPresentation {
        kind,
        status: presentation_status(&section.status),
        has_data: section.data.is_some(),
        available: section.is_available(),
        failed_items,
        record_count,
    }
}

/// Projects an owned snapshot into stable renderer-neutral section metadata.
pub fn project_analysis_snapshot(snapshot: &AnalysisDataSnapshot) -> AnalysisPresentationModel {
    let duplicate_records = snapshot.duplicates.data.as_ref().map_or(0, |groups| {
        groups.iter().fold(0u64, |total, group| {
            total.saturating_add(group.files.len() as u64)
        })
    });

    let sections = vec![
        section_presentation(AnalysisSectionKind::OwnCache, &snapshot.cache, 0),
        section_presentation(
            AnalysisSectionKind::LargeFiles,
            &snapshot.large_files,
            snapshot
                .large_files
                .data
                .as_ref()
                .map_or(0, |rows| rows.len() as u64),
        ),
        section_presentation(AnalysisSectionKind::Downloads, &snapshot.downloads, 0),
        section_presentation(
            AnalysisSectionKind::Duplicates,
            &snapshot.duplicates,
            duplicate_records,
        ),
        section_presentation(
            AnalysisSectionKind::UnusedApps,
            &snapshot.unused_apps,
            snapshot
                .unused_apps
                .data
                .as_ref()
                .map_or(0, |data| data.apps.len() as u64),
        ),
        section_presentation(
            AnalysisSectionKind::ForeignCaches,
            &snapshot.foreign_caches,
            snapshot
                .foreign_caches
                .data
                .as_ref()
                .map_or(0, |rows| rows.len() as u64),
        ),
    ];

    AnalysisPresentationModel {
        generated_at_ms: snapshot.generated_at_ms,
        has_all_files_access: snapshot.permissions.has_all_files_access,
        has_usage_access: snapshot.permissions.has_usage_access,
        available_sections: snapshot.available_section_count(),
        fully_complete: snapshot.is_fully_complete(),
        record_count: snapshot.record_count(),
        sections,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::analysis::UnusedAppResult;
    use crate::analysis_data_snapshot::{
        AnalysisDuplicateGroup, AnalysisFile, AnalysisPermissions, UnusedAppsData,
    };
    use crate::foreign_cache::ForeignCacheEntry;
    use crate::storage_scan::CacheInfo;

    #[test]
    fn projection_uses_stable_six_section_display_order() {
        let model = project_analysis_snapshot(&AnalysisDataSnapshot::empty(42));
        assert_eq!(
            model
                .sections
                .iter()
                .map(|section| section.kind)
                .collect::<Vec<_>>(),
            vec![
                AnalysisSectionKind::OwnCache,
                AnalysisSectionKind::LargeFiles,
                AnalysisSectionKind::Downloads,
                AnalysisSectionKind::Duplicates,
                AnalysisSectionKind::UnusedApps,
                AnalysisSectionKind::ForeignCaches,
            ]
        );
        assert_eq!(model.generated_at_ms, 42);
        assert_eq!(model.available_sections, 0);
        assert!(!model.fully_complete);
        assert_eq!(model.record_count, 0);
    }

    #[test]
    fn projection_preserves_all_statuses_data_presence_and_failure_counts() {
        let mut snapshot = AnalysisDataSnapshot::empty(99);
        snapshot.cache = AnalysisSection::complete(CacheInfo::default());
        snapshot.large_files = AnalysisSection::partial(Vec::new(), 3);
        snapshot.downloads = AnalysisSection::permission_denied();
        snapshot.duplicates = AnalysisSection::unsupported();
        snapshot.unused_apps = AnalysisSection::failed(Some(UnusedAppsData {
            apps: Vec::new(),
            insufficient_history: true,
            days_of_history_available: 12,
        }));
        snapshot.foreign_caches = AnalysisSection::not_run();

        let model = project_analysis_snapshot(&snapshot);
        let sections = &model.sections;
        assert_eq!(sections[0].status, AnalysisPresentationStatus::Complete);
        assert!(sections[0].has_data);
        assert!(sections[0].available);
        assert_eq!(sections[1].status, AnalysisPresentationStatus::Partial);
        assert_eq!(sections[1].failed_items, 3);
        assert!(sections[1].available);
        assert_eq!(
            sections[2].status,
            AnalysisPresentationStatus::PermissionDenied
        );
        assert!(!sections[2].has_data);
        assert_eq!(sections[3].status, AnalysisPresentationStatus::Unsupported);
        assert_eq!(sections[4].status, AnalysisPresentationStatus::Failed);
        assert!(sections[4].has_data);
        assert!(!sections[4].available);
        assert_eq!(sections[5].status, AnalysisPresentationStatus::NotRun);
        assert_eq!(model.available_sections, 2);
        assert!(!model.fully_complete);
    }

    #[test]
    fn projection_retains_permissions_and_display_record_counts() {
        let file = AnalysisFile {
            uri: "content://media/1".into(),
            name: "one.jpg".into(),
            path: "/storage/one.jpg".into(),
            size_bytes: 4096,
            is_media: true,
            location: "/storage/".into(),
            modified_time_ms: 10,
        };
        let duplicate = AnalysisDuplicateGroup {
            hash: "hash".into(),
            size_bytes: 4096,
            wasted_bytes: 4096,
            files: vec![file.clone(), file.clone()],
        };
        let mut snapshot = AnalysisDataSnapshot::empty(123);
        snapshot.permissions = AnalysisPermissions {
            has_all_files_access: true,
            has_usage_access: false,
        };
        snapshot.large_files = AnalysisSection::complete(vec![file]);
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
        snapshot.foreign_caches = AnalysisSection::complete(vec![ForeignCacheEntry {
            package_name: "example.cache".into(),
            label: "Example Cache".into(),
            cache_bytes: 512,
        }]);

        let model = project_analysis_snapshot(&snapshot);
        assert!(model.has_all_files_access);
        assert!(!model.has_usage_access);
        assert_eq!(model.sections[1].record_count, 1);
        assert_eq!(model.sections[3].record_count, 2);
        assert_eq!(model.sections[4].record_count, 1);
        assert_eq!(model.sections[5].record_count, 1);
        assert_eq!(model.record_count, 5);
    }
}
