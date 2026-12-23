//! Handle-based storage for complete Rust-owned analysis snapshots.
//!
//! The registry is independent of Android and UI frameworks. JNI adapters can
//! keep one snapshot alive while Kotlin/Compose consumes the existing result,
//! then later expose snapshot reads without changing the platform boundary.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use crate::analysis_data_snapshot::AnalysisDataSnapshot;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AnalysisDataSnapshotError {
    InvalidHandle,
    Poisoned,
}

#[derive(Default)]
pub struct AnalysisDataSnapshotRegistry {
    next_handle: AtomicU64,
    snapshots: Mutex<HashMap<u64, Arc<Mutex<AnalysisDataSnapshot>>>>,
}

impl AnalysisDataSnapshotRegistry {
    pub fn create(&self, generated_at_ms: u64) -> Result<u64, AnalysisDataSnapshotError> {
        let mut current = self.next_handle.load(Ordering::Relaxed);
        let previous = loop {
            let next = current
                .checked_add(1)
                .ok_or(AnalysisDataSnapshotError::InvalidHandle)?;
            match self.next_handle.compare_exchange_weak(
                current,
                next,
                Ordering::Relaxed,
                Ordering::Relaxed,
            ) {
                Ok(_) => break current,
                Err(actual) => current = actual,
            }
        };
        let handle = previous + 1;
        let snapshot = Arc::new(Mutex::new(AnalysisDataSnapshot::empty(generated_at_ms)));
        self.snapshots
            .lock()
            .map_err(|_| AnalysisDataSnapshotError::Poisoned)?
            .insert(handle, snapshot);
        Ok(handle)
    }

    pub fn replace(
        &self,
        handle: u64,
        snapshot: AnalysisDataSnapshot,
    ) -> Result<(), AnalysisDataSnapshotError> {
        let entry = self.entry(handle)?;
        *entry
            .lock()
            .map_err(|_| AnalysisDataSnapshotError::Poisoned)? = snapshot;
        Ok(())
    }

    pub fn snapshot(&self, handle: u64) -> Result<AnalysisDataSnapshot, AnalysisDataSnapshotError> {
        let entry = self.entry(handle)?;
        let snapshot = entry
            .lock()
            .map_err(|_| AnalysisDataSnapshotError::Poisoned)?
            .clone();
        Ok(snapshot)
    }

    /// Reads one registered snapshot while holding its per-snapshot lock.
    ///
    /// The closure cannot retain a reference beyond this call, and the complete
    /// snapshot is not cloned for read-only projections.
    pub fn read<T>(
        &self,
        handle: u64,
        read: impl FnOnce(&AnalysisDataSnapshot) -> T,
    ) -> Result<T, AnalysisDataSnapshotError> {
        let entry = self.entry(handle)?;
        let snapshot = entry
            .lock()
            .map_err(|_| AnalysisDataSnapshotError::Poisoned)?;
        Ok(read(&snapshot))
    }

    /// Mutates one registered snapshot while holding its per-snapshot lock.
    ///
    /// The closure cannot retain a reference to the snapshot beyond this call,
    /// so callers can update individual sections without cloning the complete
    /// analysis result for every JNI transfer.
    pub fn update<T>(
        &self,
        handle: u64,
        update: impl FnOnce(&mut AnalysisDataSnapshot) -> T,
    ) -> Result<T, AnalysisDataSnapshotError> {
        let entry = self.entry(handle)?;
        let mut snapshot = entry
            .lock()
            .map_err(|_| AnalysisDataSnapshotError::Poisoned)?;
        Ok(update(&mut snapshot))
    }

    pub fn destroy(&self, handle: u64) -> Result<(), AnalysisDataSnapshotError> {
        if handle == 0 {
            return Err(AnalysisDataSnapshotError::InvalidHandle);
        }
        let removed = self
            .snapshots
            .lock()
            .map_err(|_| AnalysisDataSnapshotError::Poisoned)?
            .remove(&handle);
        if removed.is_some() {
            Ok(())
        } else {
            Err(AnalysisDataSnapshotError::InvalidHandle)
        }
    }

    fn entry(
        &self,
        handle: u64,
    ) -> Result<Arc<Mutex<AnalysisDataSnapshot>>, AnalysisDataSnapshotError> {
        if handle == 0 {
            return Err(AnalysisDataSnapshotError::InvalidHandle);
        }
        self.snapshots
            .lock()
            .map_err(|_| AnalysisDataSnapshotError::Poisoned)?
            .get(&handle)
            .cloned()
            .ok_or(AnalysisDataSnapshotError::InvalidHandle)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::analysis_snapshot::AnalysisSection;

    #[test]
    fn registry_stores_and_returns_an_owned_snapshot() {
        let registry = AnalysisDataSnapshotRegistry::default();
        let handle = registry.create(100).unwrap();
        let mut snapshot = registry.snapshot(handle).unwrap();
        snapshot.large_files = AnalysisSection::complete(Vec::new());
        registry.replace(handle, snapshot.clone()).unwrap();

        let returned = registry.snapshot(handle).unwrap();
        assert_eq!(returned, snapshot);
        assert!(returned.large_files.is_available());
    }

    #[test]
    fn snapshots_are_isolated_by_handle() {
        let registry = AnalysisDataSnapshotRegistry::default();
        let first = registry.create(100).unwrap();
        let second = registry.create(200).unwrap();

        assert_ne!(first, second);
        assert_eq!(registry.snapshot(first).unwrap().generated_at_ms, 100);
        assert_eq!(registry.snapshot(second).unwrap().generated_at_ms, 200);
    }

    #[test]
    fn destroyed_and_invalid_handles_are_rejected() {
        let registry = AnalysisDataSnapshotRegistry::default();
        let handle = registry.create(100).unwrap();

        assert_eq!(
            registry.destroy(0),
            Err(AnalysisDataSnapshotError::InvalidHandle)
        );
        registry.destroy(handle).unwrap();
        assert_eq!(
            registry.snapshot(handle),
            Err(AnalysisDataSnapshotError::InvalidHandle)
        );
        assert_eq!(
            registry.destroy(handle),
            Err(AnalysisDataSnapshotError::InvalidHandle)
        );
    }

    #[test]
    fn cloned_snapshot_does_not_alias_registry_storage() {
        let registry = AnalysisDataSnapshotRegistry::default();
        let handle = registry.create(100).unwrap();
        let mut detached = registry.snapshot(handle).unwrap();
        detached.large_files = AnalysisSection::complete(Vec::new());

        assert!(!registry
            .snapshot(handle)
            .unwrap()
            .large_files
            .is_available());
    }

    #[test]
    fn incremental_section_commits_preserve_earlier_sections() {
        use crate::analysis::UnusedAppResult;
        use crate::analysis_data_snapshot::{AnalysisDuplicateGroup, AnalysisFile, UnusedAppsData};
        use crate::foreign_cache::ForeignCacheEntry;
        use crate::storage_scan::{CacheInfo, DownloadsInfo};

        let registry = AnalysisDataSnapshotRegistry::default();
        let handle = registry.create(500).unwrap();

        registry
            .update(handle, |snapshot| {
                snapshot.cache = AnalysisSection::complete(CacheInfo {
                    app_cache_bytes: 10,
                    app_cache_files: 1,
                    external_cache_bytes: 20,
                    external_cache_files: 2,
                });
            })
            .unwrap();
        assert_eq!(
            registry.snapshot(handle).unwrap().available_section_count(),
            1
        );

        registry
            .update(handle, |snapshot| {
                snapshot.large_files = AnalysisSection::complete(vec![AnalysisFile {
                    uri: "content://large/1".into(),
                    name: "large.bin".into(),
                    path: "/storage/emulated/0/large.bin".into(),
                    size_bytes: 100,
                    is_media: false,
                    location: String::new(),
                    modified_time_ms: 400,
                }]);
            })
            .unwrap();
        assert_eq!(
            registry.snapshot(handle).unwrap().available_section_count(),
            2
        );

        registry
            .update(handle, |snapshot| {
                snapshot.downloads = AnalysisSection::complete(DownloadsInfo {
                    count: 0,
                    total_bytes: 0,
                    oldest_timestamp_ms: 0,
                });
            })
            .unwrap();
        assert_eq!(
            registry.snapshot(handle).unwrap().available_section_count(),
            3
        );

        registry
            .update(handle, |snapshot| {
                snapshot.duplicates = AnalysisSection::complete(vec![AnalysisDuplicateGroup {
                    hash: "fp:fixture".into(),
                    size_bytes: 50,
                    wasted_bytes: 50,
                    files: vec![
                        AnalysisFile {
                            uri: "content://duplicate/1".into(),
                            name: "copy.bin".into(),
                            path: "/storage/emulated/0/copy.bin".into(),
                            size_bytes: 50,
                            is_media: false,
                            location: String::new(),
                            modified_time_ms: 300,
                        },
                        AnalysisFile {
                            uri: "content://duplicate/2".into(),
                            name: "copy (1).bin".into(),
                            path: "/storage/emulated/0/copy (1).bin".into(),
                            size_bytes: 50,
                            is_media: false,
                            location: String::new(),
                            modified_time_ms: 200,
                        },
                    ],
                }]);
            })
            .unwrap();
        assert_eq!(
            registry.snapshot(handle).unwrap().available_section_count(),
            4
        );

        registry
            .update(handle, |snapshot| {
                snapshot.unused_apps = AnalysisSection::complete(UnusedAppsData {
                    apps: vec![UnusedAppResult {
                        package_name: "example.app".into(),
                        label: "Example".into(),
                        last_used_ms: 100,
                    }],
                    insufficient_history: false,
                    days_of_history_available: 365,
                });
            })
            .unwrap();
        assert_eq!(
            registry.snapshot(handle).unwrap().available_section_count(),
            5
        );

        registry
            .update(handle, |snapshot| {
                snapshot.foreign_caches = AnalysisSection::complete(vec![ForeignCacheEntry {
                    package_name: "other.app".into(),
                    label: "Other".into(),
                    cache_bytes: 25,
                }]);
            })
            .unwrap();

        let completed = registry.snapshot(handle).unwrap();
        assert_eq!(completed.available_section_count(), 6);
        assert!(completed.is_fully_complete());
        assert_eq!(completed.record_count(), 5);
        assert_eq!(completed.generated_at_ms, 500);
    }

    #[test]
    fn read_projects_without_mutating_registered_snapshot() {
        let registry = AnalysisDataSnapshotRegistry::default();
        let handle = registry.create(100).unwrap();
        let generated_at = registry
            .read(handle, |snapshot| snapshot.generated_at_ms)
            .unwrap();
        assert_eq!(generated_at, 100);
        assert_eq!(registry.snapshot(handle).unwrap().generated_at_ms, 100);
    }

    #[test]
    fn update_mutates_only_the_selected_registered_snapshot() {
        let registry = AnalysisDataSnapshotRegistry::default();
        let first = registry.create(100).unwrap();
        let second = registry.create(200).unwrap();

        registry
            .update(first, |snapshot| {
                snapshot.permissions.has_usage_access = true;
            })
            .unwrap();

        assert!(
            registry
                .snapshot(first)
                .unwrap()
                .permissions
                .has_usage_access
        );
        assert!(
            !registry
                .snapshot(second)
                .unwrap()
                .permissions
                .has_usage_access
        );
    }
}
