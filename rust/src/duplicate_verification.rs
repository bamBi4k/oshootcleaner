//! End-to-end duplicate content verification over candidate groups.
//!
//! The Android host supplies a reader factory for each original MediaStore
//! index. This module owns the fingerprint/full-hash sequence, cancellation,
//! progress accounting, and per-file failure collection.

use std::collections::{HashMap, HashSet};
use std::io::{self, Read, Seek};

use crate::duplicates::{CandidateGroup, DuplicateInput};
use crate::hashing::{content_fingerprint_cancellable, full_sha256_cancellable, HashError};
use crate::scan_lifecycle::{ScanError, ScanSession, ScanStage};
use crate::verification::{verify_candidate_groups, VerifiedDuplicateGroup};
use crate::FINGERPRINT_FULL_THRESHOLD;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DuplicateHashStage {
    Fingerprint,
    FullHash,
}

#[derive(Debug)]
pub enum DuplicateHashFailureKind<E> {
    Open(E),
    Io(io::Error),
    InvalidIndex,
    MetadataMismatch,
}

#[derive(Debug)]
pub struct DuplicateHashFailure<E> {
    pub file_index: usize,
    pub stage: DuplicateHashStage,
    pub kind: DuplicateHashFailureKind<E>,
}

/// Results from reading and verifying candidate files.
///
/// processed_files counts file operations, not unique files: a large file
/// whose fingerprint matched another member is processed twice.
#[derive(Debug)]
pub struct DuplicateVerificationResult<E> {
    pub groups: Vec<VerifiedDuplicateGroup>,
    pub failures: Vec<DuplicateHashFailure<E>>,
    pub processed_files: u64,
    pub total_file_operations: u64,
}

impl<E> DuplicateVerificationResult<E> {
    /// Returns the number of distinct input indices with at least one failure.
    ///
    /// Invalid indices are included as distinct reported failures because
    /// they cannot be mapped to an input file.
    pub fn failed_file_count(&self) -> usize {
        self.failures
            .iter()
            .map(|failure| failure.file_index)
            .collect::<HashSet<_>>()
            .len()
    }

    pub fn is_complete(&self) -> bool {
        self.failures.is_empty()
    }
}

/// Fingerprints candidate files, fully hashes large-file fingerprint matches,
/// and emits only content-verified duplicate groups.
///
/// open_reader is called once for each fingerprint and a second time for
/// each large file whose fingerprint matched another member of its candidate
/// group. The Android adapter should return a fresh, seekable reader and close
/// its underlying descriptor when the session is cancelled.
///
/// A per-file open/read failure is retained and processing continues.
/// Cancellation aborts the stage and discards its in-flight result.
pub fn verify_candidate_files<R, E, F>(
    session: &ScanSession,
    files: &[DuplicateInput],
    candidates: &[CandidateGroup],
    mut open_reader: F,
) -> Result<DuplicateVerificationResult<E>, ScanError>
where
    R: Read + Seek,
    F: FnMut(usize) -> Result<R, E>,
{
    session.run_stage(ScanStage::DuplicateVerification, || {
        let mut seen = vec![false; files.len()];
        let mut indices = Vec::new();
        let mut failures = Vec::new();
        let mut normalized_candidates: Vec<CandidateGroup> = Vec::with_capacity(candidates.len());

        for candidate in candidates {
            let mut candidate_seen = HashSet::with_capacity(candidate.file_indices.len());
            let mut valid_indices = Vec::with_capacity(candidate.file_indices.len());

            for &index in &candidate.file_indices {
                if index >= files.len() {
                    failures.push(DuplicateHashFailure {
                        file_index: index,
                        stage: DuplicateHashStage::Fingerprint,
                        kind: DuplicateHashFailureKind::InvalidIndex,
                    });
                    continue;
                }

                if !candidate_seen.insert(index) {
                    continue;
                }

                // Candidate metadata is not authoritative. The hashing
                // strategy and stream length must agree with the original
                // input record, otherwise this member cannot be verified
                // safely as part of this candidate.
                if files[index].size_bytes != candidate.size_bytes {
                    failures.push(DuplicateHashFailure {
                        file_index: index,
                        stage: DuplicateHashStage::Fingerprint,
                        kind: DuplicateHashFailureKind::MetadataMismatch,
                    });
                    continue;
                }

                valid_indices.push(index);

                if !seen[index] {
                    seen[index] = true;
                    indices.push(index);
                }
            }

            normalized_candidates.push(CandidateGroup {
                file_indices: valid_indices,
                size_bytes: candidate.size_bytes,
                normalized_stem: candidate.normalized_stem.clone(),
                extension: candidate.extension.clone(),
            });
        }
        let mut fingerprints = vec![None; files.len()];
        let mut processed = 0u64;
        let mut total = indices.len() as u64;

        for &index in &indices {
            session.checkpoint(ScanStage::DuplicateVerification, processed, total)?;
            match open_reader(index) {
                Ok(mut reader) => {
                    match content_fingerprint_cancellable(
                        &mut reader,
                        files[index].size_bytes,
                        || session.is_cancelled(),
                    ) {
                        Ok(fingerprint) => fingerprints[index] = Some(fingerprint),
                        Err(HashError::Cancelled) => return Err(ScanError::Cancelled),
                        Err(HashError::Io(error)) => failures.push(DuplicateHashFailure {
                            file_index: index,
                            stage: DuplicateHashStage::Fingerprint,
                            kind: DuplicateHashFailureKind::Io(error),
                        }),
                    }
                }
                Err(error) => failures.push(DuplicateHashFailure {
                    file_index: index,
                    stage: DuplicateHashStage::Fingerprint,
                    kind: DuplicateHashFailureKind::Open(error),
                }),
            }
            processed += 1;
            session.checkpoint(ScanStage::DuplicateVerification, processed, total)?;
        }

        let mut full_hash_indices = Vec::new();
        let mut full_hash_seen = HashSet::new();

        for candidate in &normalized_candidates {
            if candidate.size_bytes <= FINGERPRINT_FULL_THRESHOLD {
                continue;
            }

            let mut buckets = HashMap::<&str, Vec<usize>>::new();
            for &index in &candidate.file_indices {
                if let Some(Some(fingerprint)) = fingerprints.get(index) {
                    buckets.entry(fingerprint.as_str()).or_default().push(index);
                }
            }

            for matching_indices in buckets.values().filter(|bucket| bucket.len() > 1) {
                for &index in matching_indices {
                    if full_hash_seen.insert(index) {
                        full_hash_indices.push(index);
                    }
                }
            }
        }

        full_hash_indices.sort_unstable();
        total += full_hash_indices.len() as u64;
        session.checkpoint(ScanStage::DuplicateVerification, processed, total)?;

        let mut full_hashes = vec![None; files.len()];
        for index in full_hash_indices {
            session.checkpoint(ScanStage::DuplicateVerification, processed, total)?;
            match open_reader(index) {
                Ok(mut reader) => {
                    match full_sha256_cancellable(&mut reader, files[index].size_bytes, || {
                        session.is_cancelled()
                    }) {
                        Ok(hash) => full_hashes[index] = Some(hash),
                        Err(HashError::Cancelled) => return Err(ScanError::Cancelled),
                        Err(HashError::Io(error)) => failures.push(DuplicateHashFailure {
                            file_index: index,
                            stage: DuplicateHashStage::FullHash,
                            kind: DuplicateHashFailureKind::Io(error),
                        }),
                    }
                }
                Err(error) => failures.push(DuplicateHashFailure {
                    file_index: index,
                    stage: DuplicateHashStage::FullHash,
                    kind: DuplicateHashFailureKind::Open(error),
                }),
            }
            processed += 1;
            session.checkpoint(ScanStage::DuplicateVerification, processed, total)?;
        }

        let groups = verify_candidate_groups(&normalized_candidates, &fingerprints, &full_hashes);

        Ok(DuplicateVerificationResult {
            groups,
            failures,
            processed_files: processed,
            total_file_operations: total,
        })
    })?
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scan_lifecycle::ScanStatus;
    use std::io::Cursor;

    fn file(key: &str, size_bytes: u64) -> DuplicateInput {
        DuplicateInput {
            canonical_key: key.to_owned(),
            name: format!("photo-{key}.jpg"),
            size_bytes,
            location: "DCIM/Camera".to_owned(),
            modified_time_ms: 1,
        }
    }

    fn candidate(indices: Vec<usize>, size_bytes: u64) -> CandidateGroup {
        CandidateGroup {
            file_indices: indices,
            size_bytes,
            normalized_stem: "photo".to_owned(),
            extension: "jpg".to_owned(),
        }
    }

    fn session_at_verification() -> ScanSession {
        let session = ScanSession::new(1);
        for stage in [
            ScanStage::LargeFiles,
            ScanStage::Downloads,
            ScanStage::DuplicateCandidates,
        ] {
            session.run_stage(stage, || ()).unwrap();
        }
        session
    }

    #[test]
    fn hashes_small_candidates_and_returns_only_exact_matches() {
        let bytes = vec![0x42; 4096];
        let files = vec![file("a", 4096), file("b", 4096), file("c", 4096)];
        let candidates = [candidate(vec![0, 1, 2], 4096)];
        let result =
            verify_candidate_files(&session_at_verification(), &files, &candidates, |_| {
                Ok::<_, ()>(Cursor::new(bytes.clone()))
            })
            .unwrap();

        assert_eq!(result.groups.len(), 1);
        assert_eq!(result.groups[0].file_indices, vec![0, 1, 2]);
        assert!(result.failures.is_empty());
        assert_eq!(result.processed_files, 3);
        assert_eq!(result.total_file_operations, 3);
    }

    #[test]
    fn large_candidates_require_matching_full_hashes() {
        let size = 300_000;
        let original = vec![0x11; size];
        let mut changed = original.clone();
        changed[150_000] ^= 0xff;
        let files = vec![file("a", size as u64), file("b", size as u64)];
        let candidates = [candidate(vec![0, 1], size as u64)];

        let result =
            verify_candidate_files(&session_at_verification(), &files, &candidates, |index| {
                Ok::<_, ()>(Cursor::new(if index == 0 {
                    original.clone()
                } else {
                    changed.clone()
                }))
            })
            .unwrap();

        assert!(result.groups.is_empty());
        assert!(result.failures.is_empty());
        assert_eq!(result.processed_files, 4);
        assert_eq!(result.total_file_operations, 4);
    }

    #[test]
    fn large_identical_files_are_fully_hashed_and_verified() {
        let size = 300_000;
        let bytes = vec![0x27; size];
        let files = vec![file("a", size as u64), file("b", size as u64)];
        let candidates = [candidate(vec![0, 1], size as u64)];

        let result =
            verify_candidate_files(&session_at_verification(), &files, &candidates, |_| {
                Ok::<_, ()>(Cursor::new(bytes.clone()))
            })
            .unwrap();

        assert_eq!(result.groups.len(), 1);
        assert_eq!(result.groups[0].file_indices, vec![0, 1]);
        assert_eq!(result.processed_files, 4);
    }

    #[test]
    fn open_failures_are_reported_without_aborting_other_files() {
        let bytes = vec![0x31; 4096];
        let files = vec![file("a", 4096), file("b", 4096)];
        let candidates = [candidate(vec![0, 1], 4096)];

        let result =
            verify_candidate_files(&session_at_verification(), &files, &candidates, |index| {
                if index == 1 {
                    Err("descriptor unavailable")
                } else {
                    Ok(Cursor::new(bytes.clone()))
                }
            })
            .unwrap();

        assert!(result.groups.is_empty());
        assert_eq!(result.failures.len(), 1);
        assert_eq!(result.failures[0].file_index, 1);
        assert!(matches!(
            &result.failures[0].kind,
            DuplicateHashFailureKind::Open(error) if *error == "descriptor unavailable"
        ));
        assert_eq!(result.processed_files, 2);
        assert!(!result.is_complete());
    }

    #[test]
    fn short_reads_are_reported_as_fingerprint_failures() {
        let files = vec![file("a", 4096), file("b", 4096)];
        let candidates = [candidate(vec![0, 1], 4096)];

        let result =
            verify_candidate_files(&session_at_verification(), &files, &candidates, |_| {
                Ok::<_, ()>(Cursor::new(vec![0x55; 128]))
            })
            .unwrap();

        assert_eq!(result.failures.len(), 2);
        assert!(result.failures.iter().all(|failure| {
            failure.stage == DuplicateHashStage::Fingerprint
                && matches!(
                    &failure.kind,
                    DuplicateHashFailureKind::Io(error)
                        if error.kind() == io::ErrorKind::UnexpectedEof
                )
        }));
        assert!(result.groups.is_empty());
    }

    #[test]
    fn large_full_hash_open_failure_is_reported_without_publishing_group() {
        let size = 300_000;
        let bytes = vec![0x31; size];
        let files = vec![file("a", size as u64), file("b", size as u64)];
        let candidates = [candidate(vec![0, 1], size as u64)];
        let mut open_counts = [0usize; 2];

        let result = verify_candidate_files(
            &session_at_verification(),
            &files,
            &candidates,
            |index| {
                open_counts[index] += 1;
                if index == 1 && open_counts[index] == 2 {
                    Err("descriptor disappeared before full hashing")
                } else {
                    Ok(Cursor::new(bytes.clone()))
                }
            },
        )
        .unwrap();

        assert!(result.groups.is_empty());
        assert_eq!(result.failures.len(), 1);
        assert_eq!(result.failures[0].file_index, 1);
        assert_eq!(result.failures[0].stage, DuplicateHashStage::FullHash);
        assert!(matches!(
            &result.failures[0].kind,
            DuplicateHashFailureKind::Open(error)
                if *error == "descriptor disappeared before full hashing"
        ));
        assert_eq!(open_counts, [2, 2]);
        assert_eq!(result.processed_files, 4);
        assert_eq!(result.total_file_operations, 4);
        assert!(!result.is_complete());
    }

    #[test]
    fn large_full_hash_short_read_is_reported_without_publishing_group() {
        let size = 300_000;
        let bytes = vec![0x42; size];
        let files = vec![file("a", size as u64), file("b", size as u64)];
        let candidates = [candidate(vec![0, 1], size as u64)];
        let mut open_counts = [0usize; 2];

        let result = verify_candidate_files(
            &session_at_verification(),
            &files,
            &candidates,
            |index| {
                open_counts[index] += 1;
                if index == 1 && open_counts[index] == 2 {
                    Ok::<_, &'static str>(Cursor::new(bytes[..64 * 1024].to_vec()))
                } else {
                    Ok(Cursor::new(bytes.clone()))
                }
            },
        )
        .unwrap();

        assert!(result.groups.is_empty());
        assert_eq!(result.failures.len(), 1);
        assert_eq!(result.failures[0].file_index, 1);
        assert_eq!(result.failures[0].stage, DuplicateHashStage::FullHash);
        assert!(matches!(
            &result.failures[0].kind,
            DuplicateHashFailureKind::Io(error)
                if error.kind() == io::ErrorKind::UnexpectedEof
        ));
        assert_eq!(open_counts, [2, 2]);
        assert_eq!(result.processed_files, 4);
        assert_eq!(result.total_file_operations, 4);
        assert!(!result.is_complete());
    }

    #[test]
    fn cancellation_during_reader_open_aborts_verification() {
        let session = session_at_verification();
        let worker = session.clone();
        let files = vec![file("a", 4096), file("b", 4096)];
        let candidates = [candidate(vec![0, 1], 4096)];

        let result = verify_candidate_files(&session, &files, &candidates, move |_| {
            worker.request_cancel();
            Ok::<_, ()>(Cursor::new(vec![0x66; 4096]))
        });

        assert!(matches!(result, Err(ScanError::Cancelled)));
        assert_eq!(session.progress().status, ScanStatus::Cancelled);
        assert_eq!(session.progress().completed_stages, 3);
    }

    #[test]
    fn invalid_indices_are_reported_without_affecting_valid_files() {
        let bytes = vec![0x42; 4096];
        let files = vec![file("a", 4096), file("b", 4096)];
        let candidates = [candidate(vec![0, 99, 1, 100], 4096)];

        let result =
            verify_candidate_files(&session_at_verification(), &files, &candidates, |_| {
                Ok::<_, ()>(Cursor::new(bytes.clone()))
            })
            .unwrap();

        assert_eq!(result.groups.len(), 1);
        assert_eq!(result.groups[0].file_indices, vec![0, 1]);
        assert_eq!(result.failures.len(), 2);
        assert!(result.failures.iter().all(|failure| {
            failure.stage == DuplicateHashStage::Fingerprint
                && matches!(&failure.kind, DuplicateHashFailureKind::InvalidIndex)
        }));
        assert_eq!(result.processed_files, 2);
        assert_eq!(result.total_file_operations, 2);
        assert!(!result.is_complete());
    }

    #[test]
    fn invalid_only_candidates_do_not_attempt_file_reads() {
        let files = vec![file("a", 4096)];
        let candidates = [candidate(vec![10, 20], 4096)];
        let mut reader_calls = 0;

        let result =
            verify_candidate_files(&session_at_verification(), &files, &candidates, |_| {
                reader_calls += 1;
                Ok::<_, ()>(Cursor::new(vec![0x42; 4096]))
            })
            .unwrap();

        assert!(result.groups.is_empty());
        assert_eq!(result.failures.len(), 2);
        assert_eq!(reader_calls, 0);
        assert_eq!(result.processed_files, 0);
        assert_eq!(result.total_file_operations, 0);
    }

    #[test]
    fn repeated_candidate_indices_are_verified_only_once() {
        let bytes = vec![0x42; 4096];
        let files = vec![file("a", 4096), file("b", 4096)];
        let candidates = [candidate(vec![0, 0, 1, 1, 0], 4096)];
        let mut reader_calls = 0;

        let result =
            verify_candidate_files(&session_at_verification(), &files, &candidates, |_| {
                reader_calls += 1;
                Ok::<_, ()>(Cursor::new(bytes.clone()))
            })
            .unwrap();

        assert_eq!(result.groups.len(), 1);
        assert_eq!(result.groups[0].file_indices, vec![0, 1]);
        assert_eq!(result.groups[0].wasted_bytes, 4096);
        assert_eq!(reader_calls, 2);
        assert_eq!(result.processed_files, 2);
        assert_eq!(result.total_file_operations, 2);
        assert!(result.failures.is_empty());
    }

    #[test]
    fn malformed_candidate_does_not_change_other_valid_groups() {
        let bytes = vec![0x42; 4096];
        let files = vec![
            file("a", 4096),
            file("b", 4096),
            file("c", 4096),
            file("d", 4096),
        ];

        let candidates = [
            candidate(vec![0, 1, 999], 4096),
            candidate(vec![2, 3], 4096),
        ];

        let result =
            verify_candidate_files(&session_at_verification(), &files, &candidates, |_| {
                Ok::<_, ()>(Cursor::new(bytes.clone()))
            })
            .unwrap();

        assert_eq!(result.groups.len(), 2);
        assert_eq!(result.groups[0].file_indices, vec![0, 1]);
        assert_eq!(result.groups[1].file_indices, vec![2, 3]);
        assert_eq!(result.groups[0].wasted_bytes, 4096);
        assert_eq!(result.groups[1].wasted_bytes, 4096);
        assert_eq!(result.failures.len(), 1);
        assert_eq!(result.failures[0].file_index, 999);
        assert_eq!(result.processed_files, 4);
        assert_eq!(result.total_file_operations, 4);
    }
    #[test]
    fn mismatched_candidate_sizes_are_rejected_before_reader_open() {
        let size = 300_000u64;
        let files = vec![file("a", size), file("b", size)];
        // Deliberately misrepresent large files as small. Without validation,
        // sampled fingerprints could be accepted as complete hashes.
        let candidates = [candidate(vec![0, 1], 4096)];
        let mut reader_calls = 0;

        let result =
            verify_candidate_files(&session_at_verification(), &files, &candidates, |_| {
                reader_calls += 1;
                Ok::<_, ()>(Cursor::new(vec![0x42; size as usize]))
            })
            .unwrap();

        assert!(result.groups.is_empty());
        assert_eq!(reader_calls, 0);
        assert_eq!(result.failures.len(), 2);
        assert!(result.failures.iter().all(|failure| {
            failure.stage == DuplicateHashStage::Fingerprint
                && matches!(&failure.kind, DuplicateHashFailureKind::MetadataMismatch)
        }));
        assert_eq!(result.failed_file_count(), 2);
        assert_eq!(result.processed_files, 0);
        assert_eq!(result.total_file_operations, 0);
    }

    #[test]
    fn mismatched_member_does_not_invalidate_matching_size_members() {
        let bytes = vec![0x42; 4096];
        let files = vec![file("a", 4096), file("b", 4096), file("c", 8192)];
        let candidates = [candidate(vec![0, 1, 2], 4096)];

        let result =
            verify_candidate_files(&session_at_verification(), &files, &candidates, |_| {
                Ok::<_, ()>(Cursor::new(bytes.clone()))
            })
            .unwrap();

        assert_eq!(result.groups.len(), 1);
        assert_eq!(result.groups[0].file_indices, vec![0, 1]);
        assert_eq!(result.failures.len(), 1);
        assert_eq!(result.failures[0].file_index, 2);
        assert!(matches!(
            &result.failures[0].kind,
            DuplicateHashFailureKind::MetadataMismatch
        ));
    }

    #[test]
    fn failed_file_count_counts_distinct_indices() {
        let files = vec![file("a", 8192)];
        let candidates = [candidate(vec![0], 4096), candidate(vec![0], 2048)];

        let result =
            verify_candidate_files(&session_at_verification(), &files, &candidates, |_| {
                Ok::<_, ()>(Cursor::new(vec![0x42; 8192]))
            })
            .unwrap();

        assert_eq!(result.failures.len(), 2);
        assert_eq!(result.failed_file_count(), 1);
        assert!(!result.is_complete());
    }
}
