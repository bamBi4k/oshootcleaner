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

    pub fn snapshot(
        &self,
        handle: u64,
    ) -> Result<AnalysisDataSnapshot, AnalysisDataSnapshotError> {
        let entry = self.entry(handle)?;
        let snapshot = entry
            .lock()
            .map_err(|_| AnalysisDataSnapshotError::Poisoned)?
            .clone();
        Ok(snapshot)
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

        assert!(!registry.snapshot(handle).unwrap().large_files.is_available());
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

        assert!(registry.snapshot(first).unwrap().permissions.has_usage_access);
        assert!(!registry.snapshot(second).unwrap().permissions.has_usage_access);
    }
}
