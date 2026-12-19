//! Coordinated, platform-independent analysis processing.
//!
//! Android supplies MediaStore metadata and file hashes. This module
//! orchestrates the existing pure-Rust processors without performing Android
//! queries or file I/O.

use crate::duplicates::{build_candidate_groups, DuplicateInput};
use crate::storage_scan::{
    filter_large_files, summarize_downloads, DownloadsInfo, LargeFileScope,
    MediaFileRecord,
};
use crate::verification::{verify_candidate_groups, VerifiedDuplicateGroup};

/// Inputs collected by the Android host for one analysis run.
///
/// Hash vectors are indexed by the same original index as `duplicate_files`.
/// Fingerprints for small files must be complete SHA-256 hashes. Large files
/// require a complete SHA-256 in `full_hashes` after fingerprint matching.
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

impl AnalysisPipelineResult {
    /// Runs all platform-independent analysis stages over one input snapshot.
    ///
    /// The caller must only pass completed source snapshots. Query errors,
    /// permission denials and per-file read failures must be tracked by the
    /// Android host and represented in the surrounding AnalysisSnapshot.
    pub fn run(input: AnalysisPipelineInput) -> Self {
        let large_files = filter_large_files(input.media_records, input.large_file_scope);
        let downloads = summarize_downloads(input.download_rows);

        let candidates = build_candidate_groups(
            &input.duplicate_files,
            input.duplicate_min_size_bytes,
        );
        let duplicate_candidate_group_count = candidates.len();
        let duplicate_candidate_file_count = candidates
            .iter()
            .map(|group| group.file_indices.len())
            .sum();

        let duplicate_groups = verify_candidate_groups(
            &candidates,
            &input.duplicate_fingerprints,
            &input.duplicate_full_hashes,
        );

        Self {
            large_files,
            downloads,
            duplicate_groups,
            duplicate_candidate_group_count,
            duplicate_candidate_file_count,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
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
}
