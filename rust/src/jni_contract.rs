//! Versioned, platform-neutral data contract for the Kotlin/JNI duplicate scanner.
//!
//! This module contains owned Rust DTOs rather than JNI types. JNI
//! array/string conversion and descriptor ownership belong in the Android
//! adapter. Keeping validation here makes the contract testable by desktop
//! Cargo without an Android toolchain.

/// Version of the duplicate-scan DTO contract. Bump for incompatible changes.
pub const DUPLICATE_SCAN_CONTRACT_VERSION: u32 = 1;

#[repr(i32)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum NativeStatusCode {
    Ok = 0,
    InvalidArgument = 1,
    InvalidHandle = 2,
    InvalidState = 3,
    Cancelled = 4,
    IoFailure = 5,
    InternalError = 6,
}

#[repr(i32)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum NativeScanStatus {
    Created = 0,
    Running = 1,
    Cancelling = 2,
    Cancelled = 3,
    Completed = 4,
    Failed = 5,
}

#[repr(i32)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum NativeScanStage {
    None = 0,
    LargeFiles = 1,
    Downloads = 2,
    DuplicateCandidates = 3,
    DuplicateVerification = 4,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct NativeFileMetadata {
    pub canonical_key: String,
    pub display_name: String,
    pub relative_path: String,
    pub size_bytes: u64,
    pub modified_time_ms: u64,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct NativeDuplicateScanRequest {
    pub contract_version: u32,
    /// Files remain in original Kotlin/MediaStore encounter order. Every
    /// returned Rust index refers to this exact vector.
    pub files: Vec<NativeFileMetadata>,
    pub minimum_size_bytes: u64,
}

impl NativeDuplicateScanRequest {
    /// Converts the owned bridge metadata into the platform-neutral candidate
    /// input without changing order or synthesizing filesystem paths.
    ///
    /// Kotlin supplies `relative_path` as the same display-location value
    /// used by DuplicateFinder's location ranking (including the volume prefix
    /// on Android Q and newer). The host separately retains each URI keyed by
    /// the corresponding original index for descriptor callbacks.
    pub fn duplicate_inputs(&self) -> Vec<crate::duplicates::DuplicateInput> {
        self.files
            .iter()
            .map(|file| crate::duplicates::DuplicateInput {
                canonical_key: file.canonical_key.clone(),
                name: file.display_name.clone(),
                size_bytes: file.size_bytes,
                location: file.relative_path.clone(),
                modified_time_ms: file.modified_time_ms,
            })
            .collect()
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct NativeProgressSnapshot {
    pub run_id: u64,
    pub status: NativeScanStatus,
    pub stage: NativeScanStage,
    pub completed_stages: u32,
    pub total_stages: u32,
    pub processed_operations: u64,
    pub total_operations: u64,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct NativeVerifiedGroup {
    pub file_indices: Vec<u32>,
    pub size_bytes: u64,
    pub wasted_bytes: u64,
}

#[repr(i32)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum NativeFailureStage {
    Fingerprint = 1,
    FullHash = 2,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct NativeFileFailure {
    pub file_index: u32,
    pub stage: NativeFailureStage,
    pub status: NativeStatusCode,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct NativeDuplicateScanResult {
    pub contract_version: u32,
    pub groups: Vec<NativeVerifiedGroup>,
    pub failures: Vec<NativeFileFailure>,
    pub processed_operations: u64,
    pub total_operations: u64,
}

impl NativeDuplicateScanResult {
    /// Encodes the result into a stable primitive-only LongArray payload.
    ///
    /// Layout:
    /// [version, overallStatus, processed, total, groupCount,
    ///  (sizeBytes, wastedBytes, indexCount, indices...)*,
    ///  failureCount, (fileIndex, stage, status)*]
    ///
    /// All unsigned values must fit a signed JNI jlong. Returning None means
    /// the result cannot be represented without truncation.
    pub fn encode(&self, overall_status: NativeStatusCode) -> Option<Vec<i64>> {
        if self.contract_version != DUPLICATE_SCAN_CONTRACT_VERSION {
            return None;
        }

        let mut values = Vec::new();
        values.push(i64::from(self.contract_version));
        values.push(i64::from(overall_status as i32));
        values.push(i64::try_from(self.processed_operations).ok()?);
        values.push(i64::try_from(self.total_operations).ok()?);
        values.push(i64::try_from(self.groups.len()).ok()?);

        for group in &self.groups {
            if group.file_indices.len() < 2 {
                return None;
            }
            values.push(i64::try_from(group.size_bytes).ok()?);
            values.push(i64::try_from(group.wasted_bytes).ok()?);
            values.push(i64::try_from(group.file_indices.len()).ok()?);
            values.extend(group.file_indices.iter().map(|index| i64::from(*index)));
        }

        values.push(i64::try_from(self.failures.len()).ok()?);
        for failure in &self.failures {
            values.push(i64::from(failure.file_index));
            values.push(i64::from(failure.stage as i32));
            values.push(i64::from(failure.status as i32));
        }
        Some(values)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ContractValidationError {
    UnsupportedVersion,
    EmptyCanonicalKey,
    TooManyFiles,
    IndexOutOfBounds,
    DuplicateIndex,
    EmptyGroup,
    IndexDoesNotFitNative,
}

/// Validates the request before any JNI-side resources are acquired.
pub fn validate_request(
    request: &NativeDuplicateScanRequest,
) -> Result<(), ContractValidationError> {
    if request.contract_version != DUPLICATE_SCAN_CONTRACT_VERSION {
        return Err(ContractValidationError::UnsupportedVersion);
    }
    if request.files.len() > u32::MAX as usize {
        return Err(ContractValidationError::TooManyFiles);
    }
    for file in &request.files {
        if file.canonical_key.is_empty() {
            return Err(ContractValidationError::EmptyCanonicalKey);
        }
    }
    Ok(())
}

/// Validates native-produced groups before converting their indices to JNI arrays.
pub fn validate_group_indices(
    groups: &[Vec<usize>],
    file_count: usize,
) -> Result<(), ContractValidationError> {
    for group in groups {
        if group.is_empty() {
            return Err(ContractValidationError::EmptyGroup);
        }
        let mut seen = std::collections::HashSet::with_capacity(group.len());
        for &index in group {
            if index > u32::MAX as usize {
                return Err(ContractValidationError::IndexDoesNotFitNative);
            }
            if index >= file_count {
                return Err(ContractValidationError::IndexOutOfBounds);
            }
            if !seen.insert(index) {
                return Err(ContractValidationError::DuplicateIndex);
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request() -> NativeDuplicateScanRequest {
        NativeDuplicateScanRequest {
            contract_version: DUPLICATE_SCAN_CONTRACT_VERSION,
            files: vec![NativeFileMetadata {
                canonical_key: "content://media/external/images/media/1".into(),
                display_name: "photo.jpg".into(),
                relative_path: "DCIM/Camera/".into(),
                size_bytes: 4096,
                modified_time_ms: 1_700_000_000_000,
            }],
            minimum_size_bytes: 64,
        }
    }

    #[test]
    fn request_conversion_preserves_original_indices_and_metadata() {
        let mut value = request();
        value.files.push(NativeFileMetadata {
            canonical_key: "content://media/external/images/media/2".into(),
            display_name: "photo copy.jpg".into(),
            relative_path: "external_primary/DCIM/Camera".into(),
            size_bytes: 4096,
            modified_time_ms: 1_700_000_000_123,
        });

        let inputs = value.duplicate_inputs();

        assert_eq!(inputs.len(), 2);
        assert_eq!(inputs[0].canonical_key, value.files[0].canonical_key);
        assert_eq!(inputs[0].name, "photo.jpg");
        assert_eq!(inputs[0].location, "DCIM/Camera/");
        assert_eq!(inputs[1].name, "photo copy.jpg");
        assert_eq!(inputs[1].location, "external_primary/DCIM/Camera");
        assert_eq!(inputs[1].modified_time_ms, 1_700_000_000_123);
    }

    #[test]
    fn accepts_a_valid_versioned_request() {
        assert_eq!(validate_request(&request()), Ok(()));
    }

    #[test]
    fn rejects_unknown_contract_versions() {
        let mut value = request();
        value.contract_version += 1;
        assert_eq!(
            validate_request(&value),
            Err(ContractValidationError::UnsupportedVersion)
        );
    }

    #[test]
    fn rejects_missing_canonical_identity() {
        let mut value = request();
        value.files[0].canonical_key.clear();
        assert_eq!(
            validate_request(&value),
            Err(ContractValidationError::EmptyCanonicalKey)
        );
    }

    #[test]
    fn accepts_non_candidates_below_the_duplicate_size_threshold() {
        let mut value = request();
        value.files[0].size_bytes = 63;
        assert_eq!(validate_request(&value), Ok(()));
    }

    #[test]
    fn validates_original_request_indices_and_rejects_duplicates() {
        assert_eq!(validate_group_indices(&[vec![0]], 1), Ok(()));
        assert_eq!(
            validate_group_indices(&[vec![0, 0]], 1),
            Err(ContractValidationError::DuplicateIndex)
        );
        assert_eq!(
            validate_group_indices(&[vec![1]], 1),
            Err(ContractValidationError::IndexOutOfBounds)
        );
        assert_eq!(
            validate_group_indices(&[Vec::new()], 1),
            Err(ContractValidationError::EmptyGroup)
        );
    }

    #[test]
    fn encodes_verified_groups_failures_and_progress_without_loss() {
        let result = NativeDuplicateScanResult {
            contract_version: DUPLICATE_SCAN_CONTRACT_VERSION,
            groups: vec![NativeVerifiedGroup {
                file_indices: vec![2, 5, 8],
                size_bytes: 4096,
                wasted_bytes: 8192,
            }],
            failures: vec![NativeFileFailure {
                file_index: 7,
                stage: NativeFailureStage::FullHash,
                status: NativeStatusCode::IoFailure,
            }],
            processed_operations: 6,
            total_operations: 7,
        };

        assert_eq!(
            result.encode(NativeStatusCode::Ok),
            Some(vec![
                1, 0, 6, 7, 1,
                4096, 8192, 3, 2, 5, 8,
                1, 7, 2, 5,
            ])
        );
    }

    #[test]
    fn rejects_result_values_that_cannot_fit_jlong() {
        let result = NativeDuplicateScanResult {
            contract_version: DUPLICATE_SCAN_CONTRACT_VERSION,
            groups: vec![NativeVerifiedGroup {
                file_indices: vec![0, 1],
                size_bytes: u64::MAX,
                wasted_bytes: 1,
            }],
            failures: Vec::new(),
            processed_operations: 2,
            total_operations: 2,
        };
        assert_eq!(result.encode(NativeStatusCode::Ok), None);
    }

    #[test]
    fn rejects_single_member_verified_groups() {
        let result = NativeDuplicateScanResult {
            contract_version: DUPLICATE_SCAN_CONTRACT_VERSION,
            groups: vec![NativeVerifiedGroup {
                file_indices: vec![0],
                size_bytes: 4096,
                wasted_bytes: 0,
            }],
            failures: Vec::new(),
            processed_operations: 1,
            total_operations: 1,
        };
        assert_eq!(result.encode(NativeStatusCode::Ok), None);
    }

    #[test]
    fn status_values_are_explicit_and_stable() {
        assert_eq!(NativeStatusCode::Ok as i32, 0);
        assert_eq!(NativeStatusCode::InternalError as i32, 6);
        assert_eq!(NativeScanStatus::Completed as i32, 4);
        assert_eq!(NativeScanStage::DuplicateVerification as i32, 4);
        assert_eq!(NativeFailureStage::FullHash as i32, 2);
    }
}
