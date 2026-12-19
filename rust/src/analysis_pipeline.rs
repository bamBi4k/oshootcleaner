//! Coordinated, platform-independent analysis processing.
//!
//! Android supplies MediaStore metadata and, for the reader-backed path, a
//! fresh seekable reader for each file index. This module orchestrates pure-Rust
//! processing without performing Android queries or acquiring descriptors.

use crate::duplicates::{build_candidate_groups, DuplicateInput};
use crate::scan_lifecycle::{ScanError, ScanSession, ScanStage};
use crate::storage_scan::{
    filter_large_files, summarize_downloads, DownloadsInfo, LargeFileScope,
    MediaFileRecord,
};
use crate::verification::{verify_candidate_groups, VerifiedDuplicateGroup};

/// Inputs collected by the Android host for one analysis run.
///
/// The pre-hashed compatibility methods use hash vectors indexed by the same
/// original index as `duplicate_files`. The reader-backed snapshot method
/// ignores these vectors and obtains hashes directly from its reader factory.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AnalysisPipelineInput {
    pub media_records: Vec<MediaFileRecord>,
    pub large_file_scope: LargeFileScope,
    /// Each row is (size in bytes, timestamp in milliseconds).
    pub download_rows: Vec<(u64, u64)>,
    pub duplicate_files: Vec<DuplicateInput>,
    pub duplicate_fingerprints: Vec<Option<String>>,
    pub duplicate_full_hashes: Vec<Option<String>>,
    pub duplicate_min_size_bytes: u64,
}

/// Results of the coordinated processing stages.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AnalysisPipelineResult {
    pub large_files: Vec<MediaFileRecord>,
    pub downloads: DownloadsInfo,
    pub duplicate_groups: Vec<VerifiedDuplicateGroup>,
    /// Number of cheap name/size candidate buckets before content checks.
    pub duplicate_candidate_group_count: usize,
    /// Number of input files participating in candidate buckets.
    pub duplicate_candidate_file_count: usize,
}

fn execute_stage<T>(
    session: Option<&ScanSession>,
    stage: ScanStage,
    operation: impl FnOnce() -> T,
) -> Result<T, ScanError> {
    match session {
        Some(session) => session.run_stage(stage, operation),
        None => Ok(operation()),
    }
}

/// Output from the reader-backed duplicate pipeline, including recoverable
/// per-file failures that the host can surface as a partial analysis section.
#[derive(Debug)]
pub struct LiveDuplicatePipelineResult<E> {
    pub duplicate_candidate_group_count: usize,
    pub duplicate_candidate_file_count: usize,
    pub verification: crate::duplicate_verification::DuplicateVerificationResult<E>,
}

impl AnalysisPipelineResult {
    /// Runs all platform-independent analysis stages over one input snapshot.
    ///
    /// The caller must only pass completed source snapshots. Query errors,
    /// permission denials and per-file read failures must be tracked by the
    /// Android host and represented in the surrounding AnalysisSnapshot.
    pub fn run(input: AnalysisPipelineInput) -> Self {
        Self::run_inner(input, None).expect("an uncontrolled analysis pipeline cannot be cancelled")
    }

    /// Runs the pipeline with ordered progress and stage-boundary cancellation.
    ///
    /// The session must be fresh and its run ID should still be current before
    /// the caller publishes the returned result. Cancellation discards the
    /// in-flight result; previously published snapshots remain the host's
    /// responsibility and should not be overwritten.
    pub fn run_cancellable(
        input: AnalysisPipelineInput,
        session: &ScanSession,
    ) -> Result<Self, ScanError> {
        Self::run_inner(input, Some(session))
    }

    /// Runs the analysis pipeline using real readers for duplicate verification.
    ///
    /// Large-file and download sections are committed as soon as their stages
    /// complete. Duplicate candidates are then fingerprinted from fresh
    /// readers, and large fingerprint matches receive a second full-hash pass.
    /// Recoverable per-file failures produce a Partial duplicates section;
    /// cancellation leaves the previous duplicates section untouched.
    ///
    /// The reader factory must return a fresh seekable reader for each call.
    /// The Android adapter remains responsible for bounded descriptor reads,
    /// closing descriptors on cancellation, and rejecting stale run IDs
    /// before publishing the snapshot.
    pub fn run_into_snapshot_with_duplicate_reader<R, E, F>(
        input: AnalysisPipelineInput,
        session: &ScanSession,
        snapshot: &mut crate::analysis_snapshot::AnalysisSnapshot,
        generated_at_ms: u64,
        open_reader: F,
    ) -> Result<LiveDuplicatePipelineResult<E>, ScanError>
    where
        R: std::io::Read + std::io::Seek,
        F: FnMut(usize) -> Result<R, E>,
    {
        use crate::analysis_snapshot::AnalysisSection;

        let large_files = session.run_stage(ScanStage::LargeFiles, || {
            filter_large_files(input.media_records, input.large_file_scope)
        })?;
        snapshot.large_files = AnalysisSection::complete(large_files);
        snapshot.generated_at_ms = generated_at_ms;

        let downloads = session.run_stage(ScanStage::Downloads, || {
            summarize_downloads(input.download_rows)
        })?;
        snapshot.downloads = AnalysisSection::complete(downloads);
        snapshot.generated_at_ms = generated_at_ms;

        let (candidates, candidate_group_count, candidate_file_count) =
            session.run_stage(ScanStage::DuplicateCandidates, || {
                let candidates = build_candidate_groups(
                    &input.duplicate_files,
                    input.duplicate_min_size_bytes,
                );
                let group_count = candidates.len();
                let file_count: usize = candidates
                    .iter()
                    .map(|group| group.file_indices.len())
                    .sum();
                (candidates, group_count, file_count)
            })?;

        let verification = crate::duplicate_verification::verify_candidate_files(
            session,
            &input.duplicate_files,
            &candidates,
            open_reader,
        )?;

        session.finish()?;

        snapshot.duplicates = if verification.failures.is_empty() {
            AnalysisSection::complete(verification.groups.clone())
        } else {
            AnalysisSection::partial(
                verification.groups.clone(),
                verification.failed_file_count() as u64,
            )
        };
        snapshot.generated_at_ms = generated_at_ms;

        Ok(LiveDuplicatePipelineResult {
            duplicate_candidate_group_count: candidate_group_count,
            duplicate_candidate_file_count: candidate_file_count,
            verification,
        })
    }

    /// Runs the pipeline while committing each completed section directly
    /// into an existing snapshot.
    ///
    /// Sections outside this pipeline (cache, unused apps and foreign caches)
    /// are preserved. If cancellation occurs, sections completed before the
    /// cancellation remain updated, while the active and later sections keep
    /// their previous values. The host must still reject stale run IDs before
    /// publishing or persisting the snapshot.
    pub fn run_into_snapshot(
        input: AnalysisPipelineInput,
        session: &ScanSession,
        snapshot: &mut crate::analysis_snapshot::AnalysisSnapshot,
        generated_at_ms: u64,
    ) -> Result<(), ScanError> {
        use crate::analysis_snapshot::AnalysisSection;

        let large_files = session.run_stage(ScanStage::LargeFiles, || {
            filter_large_files(input.media_records, input.large_file_scope)
        })?;
        snapshot.large_files = AnalysisSection::complete(large_files);
        snapshot.generated_at_ms = generated_at_ms;

        let downloads = session.run_stage(ScanStage::Downloads, || {
            summarize_downloads(input.download_rows)
        })?;
        snapshot.downloads = AnalysisSection::complete(downloads);
        snapshot.generated_at_ms = generated_at_ms;

        let (candidates, _, _) = session.run_stage(ScanStage::DuplicateCandidates, || {
            let candidates = build_candidate_groups(
                &input.duplicate_files,
                input.duplicate_min_size_bytes,
            );
            let group_count = candidates.len();
            let file_count: usize = candidates
                .iter()
                .map(|group| group.file_indices.len())
                .sum();
            (candidates, group_count, file_count)
        })?;

        let duplicate_groups = session.run_stage(ScanStage::DuplicateVerification, || {
            verify_candidate_groups(
                &candidates,
                &input.duplicate_fingerprints,
                &input.duplicate_full_hashes,
            )
        })?;
        session.finish()?;
        snapshot.duplicates = AnalysisSection::complete(duplicate_groups);
        snapshot.generated_at_ms = generated_at_ms;
        Ok(())
    }

    fn run_inner(
        input: AnalysisPipelineInput,
        session: Option<&ScanSession>,
    ) -> Result<Self, ScanError> {
        let large_files = execute_stage(session, ScanStage::LargeFiles, || {
            filter_large_files(input.media_records, input.large_file_scope)
        })?;

        let downloads = execute_stage(session, ScanStage::Downloads, || {
            summarize_downloads(input.download_rows)
        })?;

        let (candidates, duplicate_candidate_group_count, duplicate_candidate_file_count) =
            execute_stage(session, ScanStage::DuplicateCandidates, || {
                let candidates = build_candidate_groups(
                    &input.duplicate_files,
                    input.duplicate_min_size_bytes,
                );
                let group_count = candidates.len();
                let file_count = candidates
                    .iter()
                    .map(|group| group.file_indices.len())
                    .sum();
                (candidates, group_count, file_count)
            })?;

        let duplicate_groups = execute_stage(
            session,
            ScanStage::DuplicateVerification,
            || {
                verify_candidate_groups(
                    &candidates,
                    &input.duplicate_fingerprints,
                    &input.duplicate_full_hashes,
                )
            },
        )?;

        if let Some(session) = session {
            session.finish()?;
        }

        Ok(Self {
            large_files,
            downloads,
            duplicate_groups,
            duplicate_candidate_group_count,
            duplicate_candidate_file_count,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scan_lifecycle::{ScanCoordinator, ScanStatus};
    use crate::storage_scan::{MediaCategory, StorageVolume};
    use crate::FINGERPRINT_FULL_THRESHOLD;

    fn media(uri: &str, size: u64, category: MediaCategory) -> MediaFileRecord {
        MediaFileRecord {
            uri: uri.to_owned(),
            name: format!("{uri}.bin"),
            location: "DCIM/Camera/".to_owned(),
            volume: StorageVolume::Internal,
            size_bytes: size,
            modified_time_ms: 100,
            category,
        }
    }

    fn duplicate(key: &str, name: &str, size: u64) -> DuplicateInput {
        DuplicateInput {
            canonical_key: key.to_owned(),
            name: name.to_owned(),
            size_bytes: size,
            location: "DCIM/Camera/".to_owned(),
            modified_time_ms: 100,
        }
    }

    fn base_input() -> AnalysisPipelineInput {
        AnalysisPipelineInput {
            media_records: Vec::new(),
            large_file_scope: LargeFileScope::default(),
            download_rows: Vec::new(),
            duplicate_files: Vec::new(),
            duplicate_fingerprints: Vec::new(),
            duplicate_full_hashes: Vec::new(),
            duplicate_min_size_bytes: 64,
        }
    }

    #[test]
    fn runs_large_file_and_download_stages_together() {
        let mut input = base_input();
        input.large_file_scope = LargeFileScope {
            threshold_bytes: 100,
            ..LargeFileScope::default()
        };
        input.media_records = vec![
            media("small", 99, MediaCategory::Image),
            media("large", 200, MediaCategory::Video),
        ];
        input.download_rows = vec![(100, 3_000), (200, 2_000)];

        let result = AnalysisPipelineResult::run(input);

        assert_eq!(result.large_files.len(), 1);
        assert_eq!(result.large_files[0].uri, "large");
        assert_eq!(result.downloads.count, 2);
        assert_eq!(result.downloads.total_bytes, 300);
        assert_eq!(result.downloads.oldest_timestamp_ms, 2_000);
    }

    #[test]
    fn duplicate_stages_only_emit_content_verified_groups() {
        let mut input = base_input();
        input.duplicate_files = vec![
            duplicate("a", "holiday.jpg", 4096),
            duplicate("b", "holiday copy.jpg", 4096),
            duplicate("c", "holiday (2).jpg", 4096),
        ];
        input.duplicate_fingerprints = vec![
            Some("same-content-hash".to_owned()),
            Some("same-content-hash".to_owned()),
            Some("different-content-hash".to_owned()),
        ];

        let result = AnalysisPipelineResult::run(input);

        assert_eq!(result.duplicate_candidate_group_count, 1);
        assert_eq!(result.duplicate_candidate_file_count, 3);
        assert_eq!(result.duplicate_groups.len(), 1);
        assert_eq!(result.duplicate_groups[0].file_indices, vec![0, 1]);
        assert_eq!(result.duplicate_groups[0].wasted_bytes, 4096);
    }

    #[test]
    fn large_duplicate_candidates_require_full_hash_confirmation() {
        let mut input = base_input();
        let size = FINGERPRINT_FULL_THRESHOLD + 1;
        input.duplicate_files = vec![
            duplicate("a", "video.mp4", size),
            duplicate("b", "video copy.mp4", size),
        ];
        input.duplicate_fingerprints = vec![
            Some("matching-head-tail".to_owned()),
            Some("matching-head-tail".to_owned()),
        ];
        input.duplicate_full_hashes = vec![
            Some("full-hash-a".to_owned()),
            Some("full-hash-b".to_owned()),
        ];

        let result = AnalysisPipelineResult::run(input);

        assert_eq!(result.duplicate_candidate_group_count, 1);
        assert!(result.duplicate_groups.is_empty());
    }

    #[test]
    fn missing_hash_data_never_creates_false_duplicates() {
        let mut input = base_input();
        input.duplicate_files = vec![
            duplicate("a", "photo.jpg", 4096),
            duplicate("b", "photo copy.jpg", 4096),
        ];
        input.duplicate_fingerprints = vec![Some("same".to_owned()), None];

        let result = AnalysisPipelineResult::run(input);
        assert_eq!(result.duplicate_candidate_group_count, 1);
        assert!(result.duplicate_groups.is_empty());
    }

    #[test]
    fn empty_inputs_produce_valid_empty_outputs() {
        let result = AnalysisPipelineResult::run(base_input());

        assert!(result.large_files.is_empty());
        assert_eq!(result.downloads, DownloadsInfo::default());
        assert!(result.duplicate_groups.is_empty());
        assert_eq!(result.duplicate_candidate_group_count, 0);
        assert_eq!(result.duplicate_candidate_file_count, 0);
    }

    #[test]
    fn cancellable_pipeline_completes_all_stages_and_reports_progress() {
        let coordinator = ScanCoordinator::default();
        let session = coordinator.start();

        let result = AnalysisPipelineResult::run_cancellable(base_input(), &session).unwrap();

        assert!(result.large_files.is_empty());
        let progress = session.progress();
        assert_eq!(progress.status, ScanStatus::Completed);
        assert_eq!(progress.completed_stages, 4);
        assert_eq!(progress.run_id, 1);
    }

    #[test]
    fn snapshot_pipeline_updates_only_its_owned_sections() {
        use crate::analysis_snapshot::{AnalysisSection, AnalysisSnapshot};
        use crate::foreign_cache::ForeignCacheEntry;
        use crate::storage_scan::CacheInfo;

        let mut snapshot = AnalysisSnapshot::empty(10);
        snapshot.cache = AnalysisSection::complete(CacheInfo {
            app_cache_bytes: 123,
            ..CacheInfo::default()
        });
        snapshot.unused_apps = AnalysisSection::complete(Vec::new());
        snapshot.foreign_caches = AnalysisSection::complete(vec![ForeignCacheEntry {
            package_name: "existing.app".to_owned(),
            label: "Existing".to_owned(),
            cache_bytes: 50,
        }]);

        let coordinator = ScanCoordinator::default();
        let session = coordinator.start();
        AnalysisPipelineResult::run_into_snapshot(base_input(), &session, &mut snapshot, 99)
            .unwrap();

        assert_eq!(snapshot.generated_at_ms, 99);
        assert_eq!(
            snapshot.large_files.status,
            AnalysisSection::<Vec<MediaFileRecord>>::complete(Vec::new()).status
        );
        assert_eq!(snapshot.downloads.data, Some(DownloadsInfo::default()));
        assert_eq!(snapshot.duplicates.data, Some(Vec::new()));
        assert_eq!(snapshot.cache.data.unwrap().app_cache_bytes, 123);
        assert_eq!(snapshot.unused_apps.data, Some(Vec::new()));
        assert_eq!(
            snapshot.foreign_caches.data.as_ref().unwrap()[0].package_name,
            "existing.app"
        );
    }

    #[test]
    fn cancelled_snapshot_pipeline_preserves_existing_sections() {
        use crate::analysis_snapshot::{AnalysisSection, AnalysisSnapshot};
        use crate::storage_scan::CacheInfo;

        let mut snapshot = AnalysisSnapshot::empty(10);
        snapshot.cache = AnalysisSection::complete(CacheInfo {
            app_cache_bytes: 456,
            ..CacheInfo::default()
        });
        snapshot.large_files =
            AnalysisSection::complete(vec![media("previous", 500, MediaCategory::Image)]);

        let coordinator = ScanCoordinator::default();
        let session = coordinator.start();
        session.request_cancel();

        assert_eq!(
            AnalysisPipelineResult::run_into_snapshot(base_input(), &session, &mut snapshot, 99,),
            Err(ScanError::Cancelled)
        );

        assert_eq!(snapshot.generated_at_ms, 10);
        assert_eq!(snapshot.cache.data.unwrap().app_cache_bytes, 456);
        assert_eq!(
            snapshot.large_files.data.as_ref().unwrap()[0].uri,
            "previous"
        );
        assert_eq!(
            snapshot.downloads.status,
            crate::analysis_snapshot::SectionStatus::NotRun
        );
    }

    #[test]
    fn cancelled_pipeline_does_not_publish_a_result() {
        let coordinator = ScanCoordinator::default();
        let session = coordinator.start();
        session.request_cancel();

        assert_eq!(
            AnalysisPipelineResult::run_cancellable(base_input(), &session),
            Err(ScanError::Cancelled)
        );
        assert_eq!(session.progress().status, ScanStatus::Cancelled);
    }

    #[test]
    fn reader_backed_pipeline_verifies_files_and_commits_duplicate_section() {
        use crate::analysis_snapshot::{AnalysisSnapshot, SectionStatus};
        use std::io::Cursor;

        let mut input = base_input();
        input.duplicate_files = vec![
            duplicate("a", "holiday.jpg", 4096),
            duplicate("b", "holiday copy.jpg", 4096),
        ];
        let bytes = vec![0x42; 4096];
        let mut snapshot = AnalysisSnapshot::empty(10);
        let session = ScanCoordinator::default().start();

        let result = AnalysisPipelineResult::run_into_snapshot_with_duplicate_reader(
            input,
            &session,
            &mut snapshot,
            99,
            |_| Ok::<_, ()>(Cursor::new(bytes.clone())),
        )
        .unwrap();

        assert_eq!(result.duplicate_candidate_group_count, 1);
        assert_eq!(result.duplicate_candidate_file_count, 2);
        assert_eq!(result.verification.groups.len(), 1);
        assert_eq!(result.verification.groups[0].file_indices, vec![0, 1]);
        assert_eq!(snapshot.duplicates.status, SectionStatus::Complete);
        assert_eq!(snapshot.duplicates.data.as_ref().unwrap().len(), 1);
        assert_eq!(snapshot.generated_at_ms, 99);
        assert_eq!(session.progress().status, ScanStatus::Completed);
    }

    #[test]
    fn reader_backed_pipeline_marks_recoverable_file_errors_as_partial() {
        use crate::analysis_snapshot::{AnalysisSnapshot, SectionStatus};
        use std::io::Cursor;

        let mut input = base_input();
        input.duplicate_files = vec![
            duplicate("a", "holiday.jpg", 4096),
            duplicate("b", "holiday copy.jpg", 4096),
        ];
        let bytes = vec![0x42; 4096];
        let mut snapshot = AnalysisSnapshot::empty(10);
        let session = ScanCoordinator::default().start();

        let result = AnalysisPipelineResult::run_into_snapshot_with_duplicate_reader(
            input,
            &session,
            &mut snapshot,
            99,
            |index| {
                if index == 1 {
                    Err("content descriptor unavailable")
                } else {
                    Ok(Cursor::new(bytes.clone()))
                }
            },
        )
        .unwrap();

        assert_eq!(result.verification.failed_file_count(), 1);
        assert_eq!(
            snapshot.duplicates.status,
            SectionStatus::Partial { failed_items: 1 }
        );
        assert_eq!(snapshot.duplicates.data, Some(Vec::new()));
        assert_eq!(session.progress().status, ScanStatus::Completed);
    }

    #[test]
    fn cancelled_reader_backed_pipeline_preserves_previous_duplicate_section() {
        use crate::analysis_snapshot::{AnalysisSection, AnalysisSnapshot};
        use std::io::Cursor;

        let mut input = base_input();
        input.duplicate_files = vec![
            duplicate("a", "holiday.jpg", 4096),
            duplicate("b", "holiday copy.jpg", 4096),
        ];
        let mut snapshot = AnalysisSnapshot::empty(10);
        snapshot.duplicates = AnalysisSection::complete(Vec::new());
        let session = ScanCoordinator::default().start();
        let worker = session.clone();

        let result = AnalysisPipelineResult::run_into_snapshot_with_duplicate_reader(
            input,
            &session,
            &mut snapshot,
            99,
            move |_| {
                worker.request_cancel();
                Ok::<_, ()>(Cursor::new(vec![0x42; 4096]))
            },
        );

        assert!(matches!(result, Err(ScanError::Cancelled)));
        assert_eq!(
            snapshot.duplicates.status,
            AnalysisSection::complete(Vec::<VerifiedDuplicateGroup>::new()).status
        );
        assert_eq!(snapshot.generated_at_ms, 99);
        assert_eq!(session.progress().status, ScanStatus::Cancelled);
    }
}
