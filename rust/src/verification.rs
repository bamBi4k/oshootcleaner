//! Exact duplicate verification after candidate fingerprinting.
//!
//! Small files use their full-content fingerprint. Large files require a
//! matching full SHA-256 hash. Verified identities are consolidated across
//! overlapping candidate groups so a file cannot appear in multiple output
//! groups for the same content.

use std::collections::{HashMap, HashSet};

use crate::duplicates::CandidateGroup;
use crate::FINGERPRINT_FULL_THRESHOLD;

/// A content-verified duplicate group. Indices refer to the original input
/// snapshot supplied to candidate preparation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VerifiedDuplicateGroup {
    pub file_indices: Vec<usize>,
    pub size_bytes: u64,
    pub wasted_bytes: u64,
}

/// Converts candidate groups into verified groups.
///
/// Hash arrays are indexed by the original file index. Missing hashes are
/// ignored. Duplicate indices within a candidate are ignored. Verified
/// content identities are merged across candidates, including overlapping
/// candidates.
///
/// For files larger than the fingerprint window, a matching fingerprint is
/// never sufficient: a matching full hash is mandatory.
pub fn verify_candidate_groups(
    candidates: &[CandidateGroup],
    fingerprints: &[Option<String>],
    full_hashes: &[Option<String>],
) -> Vec<VerifiedDuplicateGroup> {
    let mut verified = Vec::new();

    // Kotlin verifies each filename candidate independently. Preserve that
    // boundary even when two different candidate groups happen to contain
    // identical bytes.
    for candidate in candidates {
        let mut candidate_seen = HashSet::with_capacity(candidate.file_indices.len());
        let mut fingerprint_buckets: Vec<(&str, Vec<usize>)> = Vec::new();
        let mut fingerprint_positions = HashMap::<&str, usize>::new();

        for &file_index in &candidate.file_indices {
            if !candidate_seen.insert(file_index) {
                continue;
            }

            let Some(Some(fingerprint)) = fingerprints.get(file_index) else {
                continue;
            };

            let position = *fingerprint_positions
                .entry(fingerprint.as_str())
                .or_insert_with(|| {
                    fingerprint_buckets.push((fingerprint.as_str(), Vec::new()));
                    fingerprint_buckets.len() - 1
                });
            fingerprint_buckets[position].1.push(file_index);
        }

        for (_, fingerprint_matches) in fingerprint_buckets {
            if fingerprint_matches.len() < 2 {
                continue;
            }

            if candidate.size_bytes <= FINGERPRINT_FULL_THRESHOLD {
                push_group(&mut verified, fingerprint_matches, candidate.size_bytes);
                continue;
            }

            let mut full_hash_buckets: Vec<(&str, Vec<usize>)> = Vec::new();
            let mut full_hash_positions = HashMap::<&str, usize>::new();

            for file_index in fingerprint_matches {
                let Some(Some(full_hash)) = full_hashes.get(file_index) else {
                    continue;
                };

                let position = *full_hash_positions
                    .entry(full_hash.as_str())
                    .or_insert_with(|| {
                        full_hash_buckets.push((full_hash.as_str(), Vec::new()));
                        full_hash_buckets.len() - 1
                    });
                full_hash_buckets[position].1.push(file_index);
            }

            for (_, full_matches) in full_hash_buckets {
                if full_matches.len() >= 2 {
                    push_group(&mut verified, full_matches, candidate.size_bytes);
                }
            }
        }
    }

    // Stable sorting mirrors Kotlin's sortedWith: equal wasted-byte and size
    // ranks retain the candidate/fingerprint encounter order above.
    verified.sort_by(|a, b| {
        b.wasted_bytes
            .cmp(&a.wasted_bytes)
            .then_with(|| b.size_bytes.cmp(&a.size_bytes))
    });

    verified
}

fn push_group(output: &mut Vec<VerifiedDuplicateGroup>, file_indices: Vec<usize>, size_bytes: u64) {
    let duplicate_count = file_indices.len().saturating_sub(1) as u64;
    output.push(VerifiedDuplicateGroup {
        file_indices,
        size_bytes,
        wasted_bytes: size_bytes.saturating_mul(duplicate_count),
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn candidate(indices: Vec<usize>, size_bytes: u64) -> CandidateGroup {
        CandidateGroup {
            file_indices: indices,
            size_bytes,
            normalized_stem: "photo".into(),
            extension: "jpg".into(),
        }
    }

    fn hashes(values: &[&str]) -> Vec<Option<String>> {
        values
            .iter()
            .map(|value| Some((*value).to_owned()))
            .collect()
    }

    #[test]
    fn small_files_are_verified_by_the_full_fingerprint() {
        let candidates = [candidate(vec![0, 1, 2], 4096)];
        let fingerprints = hashes(&["same", "same", "different"]);
        let full_hashes = vec![None; 3];

        let groups = verify_candidate_groups(&candidates, &fingerprints, &full_hashes);
        assert_eq!(groups.len(), 1);
        assert_eq!(groups[0].file_indices, vec![0, 1]);
        assert_eq!(groups[0].wasted_bytes, 4096);
    }

    #[test]
    fn large_files_require_matching_full_hashes() {
        let size = FINGERPRINT_FULL_THRESHOLD + 1;
        let candidates = [candidate(vec![0, 1, 2, 3], size)];
        let fingerprints = hashes(&["same-fingerprint"; 4]);
        let full_hashes = hashes(&["same-content", "different-content", "same-content", ""]);

        let groups = verify_candidate_groups(&candidates, &fingerprints, &full_hashes);
        assert_eq!(groups.len(), 1);
        assert_eq!(groups[0].file_indices, vec![0, 2]);
        assert_eq!(groups[0].wasted_bytes, size);
    }

    #[test]
    fn missing_hashes_never_create_duplicate_groups() {
        let candidates = [candidate(vec![0, 1], 8192)];
        let fingerprints = vec![Some("same".into()), None];
        let full_hashes = vec![None, None];

        assert!(verify_candidate_groups(&candidates, &fingerprints, &full_hashes).is_empty());
    }

    #[test]
    fn large_file_without_full_hash_is_not_reported() {
        let size = FINGERPRINT_FULL_THRESHOLD + 1;
        let candidates = [candidate(vec![0, 1], size)];
        let fingerprints = hashes(&["same", "same"]);
        let full_hashes = vec![None, None];

        assert!(verify_candidate_groups(&candidates, &fingerprints, &full_hashes).is_empty());
    }

    #[test]
    fn groups_are_ranked_by_wasted_bytes() {
        let candidates = [candidate(vec![0, 1], 100), candidate(vec![2, 3, 4], 80)];
        let fingerprints = hashes(&["a", "a", "b", "b", "b"]);
        let full_hashes = vec![None; 5];

        let groups = verify_candidate_groups(&candidates, &fingerprints, &full_hashes);
        assert_eq!(groups.len(), 2);
        assert_eq!(groups[0].wasted_bytes, 160);
        assert_eq!(groups[1].wasted_bytes, 100);
    }

    #[test]
    fn overlapping_candidates_preserve_kotlin_candidate_boundaries() {
        let candidates = [candidate(vec![0, 1], 4096), candidate(vec![1, 2], 4096)];
        let fingerprints = hashes(&["same", "same", "same"]);
        let full_hashes = vec![None; 3];

        let groups = verify_candidate_groups(&candidates, &fingerprints, &full_hashes);

        assert_eq!(groups.len(), 2);
        assert_eq!(groups[0].file_indices, vec![0, 1]);
        assert_eq!(groups[1].file_indices, vec![1, 2]);
        assert_eq!(groups[0].wasted_bytes, 4096);
        assert_eq!(groups[1].wasted_bytes, 4096);
    }

    #[test]
    fn identical_content_from_separate_candidates_remains_separate() {
        let candidates = [candidate(vec![0, 1], 4096), candidate(vec![2, 3], 4096)];
        let fingerprints = hashes(&["same", "same", "same", "same"]);
        let full_hashes = vec![None; 4];

        let groups = verify_candidate_groups(&candidates, &fingerprints, &full_hashes);

        assert_eq!(groups.len(), 2);
        assert_eq!(groups[0].file_indices, vec![0, 1]);
        assert_eq!(groups[1].file_indices, vec![2, 3]);
        assert_eq!(groups[0].wasted_bytes, 4096);
        assert_eq!(groups[1].wasted_bytes, 4096);
    }

    #[test]
    fn equal_rank_groups_preserve_candidate_encounter_order() {
        let candidates = [candidate(vec![4, 5], 4096), candidate(vec![0, 1], 4096)];
        let fingerprints = hashes(&["a", "a", "unused", "unused", "b", "b"]);
        let full_hashes = vec![None; 6];

        let groups = verify_candidate_groups(&candidates, &fingerprints, &full_hashes);

        assert_eq!(groups.len(), 2);
        assert_eq!(groups[0].file_indices, vec![4, 5]);
        assert_eq!(groups[1].file_indices, vec![0, 1]);
    }

    #[test]
    fn repeated_indices_do_not_inflate_duplicate_counts() {
        let candidates = [candidate(vec![0, 0, 1, 1, 0], 4096)];
        let fingerprints = hashes(&["same", "same"]);
        let full_hashes = vec![None; 2];

        let groups = verify_candidate_groups(&candidates, &fingerprints, &full_hashes);

        assert_eq!(groups.len(), 1);
        assert_eq!(groups[0].file_indices, vec![0, 1]);
        assert_eq!(groups[0].wasted_bytes, 4096);
    }

    #[test]
    fn identical_content_from_separate_candidates_remains_separate() {
        let candidates = [candidate(vec![0, 1], 4096), candidate(vec![2, 3], 4096)];
        let fingerprints = hashes(&["same", "same", "same", "same"]);
        let full_hashes = vec![None; 4];

        let groups = verify_candidate_groups(&candidates, &fingerprints, &full_hashes);

        assert_eq!(groups.len(), 2);
        assert_eq!(groups[0].file_indices, vec![0, 1]);
        assert_eq!(groups[1].file_indices, vec![2, 3]);
        assert_eq!(groups[0].wasted_bytes, 4096);
        assert_eq!(groups[1].wasted_bytes, 4096);
    }

    #[test]
    fn equal_rank_groups_have_deterministic_index_order() {
        let candidates = [candidate(vec![4, 5], 4096), candidate(vec![0, 1], 4096)];
        let fingerprints = hashes(&["a", "a", "unused", "unused", "b", "b"]);
        let full_hashes = vec![None; 6];

        let groups = verify_candidate_groups(&candidates, &fingerprints, &full_hashes);

        assert_eq!(groups.len(), 2);
        assert_eq!(groups[0].file_indices, vec![4, 5]);
        assert_eq!(groups[1].file_indices, vec![0, 1]);
    }
}
