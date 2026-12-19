//! End-to-end duplicate content verification over candidate groups.
//!
//! The Android host supplies a reader factory for each original MediaStore
//! index. This module owns the fingerprint/full-hash sequence, cancellation,
//! progress accounting, and per-file failure collection.

use std::collections::{HashMap, HashSet};
use std::io::{self, Read, Seek};

use crate::duplicates::{CandidateGroup, DuplicateInput};
use crate::hashing::{
    content_fingerprint_cancellable, full_sha256_cancellable, HashError,
};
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
    pub fn failed_file_count(&self) -> usize {
        self.failures.len()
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

        for candidate in candidates {
            for &index in &candidate.file_indices {
                if index >= files.len() {
                    failures.push(DuplicateHashFailure {
                        file_index: index,
                        stage: DuplicateHashStage::Fingerprint,
                        kind: DuplicateHashFailureKind::InvalidIndex,
                    });
                } else if !seen[index] {
                    seen[index] = true;
                    indices.push(index);
                }
            }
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

        for candidate in candidates {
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

        total += full_hash_indices.len() as u64;
        session.checkpoint(ScanStage::DuplicateVerification, processed, total)?;

        let mut full_hashes = vec![None; files.len()];
        for index in full_hash_indices {
            session.checkpoint(ScanStage::DuplicateVerification, processed, total)?;
            match open_reader(index) {
                Ok(mut reader) => {
                    match full_sha256_cancellable(
                        &mut reader,
                        files[index].size_bytes,
                        || session.is_cancelled(),
                    ) {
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

        let groups = verify_candidate_groups(candidates, &fingerprints, &full_hashes);

        Ok(DuplicateVerificationResult {
            groups,
            failures,
            processed_files: processed,
            total_file_operations: total,
        })
    })?
}
