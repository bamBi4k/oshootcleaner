//! Safe native scan-session handle registry.
//!
//! The registry exposes opaque integer tokens rather than Rust pointers. It
//! owns each session while registered; workers may hold an Arc clone so a
//! concurrent destroy can request cancellation and remove the public handle
//! without invalidating memory currently in use.

use crate::jni_contract::{
    NativeProgressSnapshot, NativeScanStage, NativeScanStatus, NativeStatusCode,
};
use crate::scan_lifecycle::{ScanCoordinator, ScanSession, ScanStage, ScanStatus};
use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard};

#[derive(Default)]
struct RegistryState {
    next_handle: u64,
    sessions: HashMap<u64, Arc<ScanSession>>,
}

/// Thread-safe owner of native scan sessions.
///
/// Handles are process-local capabilities. They are never pointers, are not
/// stable across process restarts, and must be treated as opaque by Kotlin.
#[derive(Default)]
pub struct NativeSessionRegistry {
    coordinator: ScanCoordinator,
    state: Mutex<RegistryState>,
}

impl NativeSessionRegistry {
    fn lock_state(&self) -> MutexGuard<'_, RegistryState> {
        self.state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// Creates a running session and returns its opaque non-zero handle.
    pub fn create_session(&self) -> u64 {
        self.insert_session(Arc::new(self.coordinator.start()))
    }

    /// Creates a session whose first three stages were completed by the
    /// Kotlin MediaStore/candidate pipeline. Native content verification is
    /// therefore the next stage and remains visible as stage four.
    pub fn create_verification_session(&self) -> u64 {
        let session = Arc::new(self.coordinator.start_for_duplicate_verification());
        self.insert_session(session)
    }

    fn insert_session(&self, session: Arc<ScanSession>) -> u64 {
        let mut state = self.lock_state();
        let handle = loop {
            state.next_handle = state.next_handle.wrapping_add(1);
            if state.next_handle != 0 && !state.sessions.contains_key(&state.next_handle) {
                break state.next_handle;
            }
        };
        state.sessions.insert(handle, session);
        handle
    }

    /// Returns a strong session reference for a worker.
    ///
    /// The worker must periodically call the existing scan lifecycle
    /// checkpoints. A clone remains memory-safe if the public handle is
    /// destroyed concurrently.
    pub fn session(&self, handle: u64) -> Result<Arc<ScanSession>, NativeStatusCode> {
        if handle == 0 {
            return Err(NativeStatusCode::InvalidHandle);
        }
        self.lock_state()
            .sessions
            .get(&handle)
            .cloned()
            .ok_or(NativeStatusCode::InvalidHandle)
    }

    /// Requests cooperative cancellation without removing the handle.
    pub fn cancel(&self, handle: u64) -> Result<(), NativeStatusCode> {
        let session = self.session(handle)?;
        session.request_cancel();
        Ok(())
    }

    /// Reads a consistent progress snapshot for a registered session.
    pub fn progress(&self, handle: u64) -> Result<NativeProgressSnapshot, NativeStatusCode> {
        let session = self.session(handle)?;
        let progress = session.progress();
        let status = match progress.status {
            ScanStatus::Running => NativeScanStatus::Running,
            ScanStatus::Cancelling => NativeScanStatus::Cancelling,
            ScanStatus::Cancelled => NativeScanStatus::Cancelled,
            ScanStatus::Completed => NativeScanStatus::Completed,
            ScanStatus::Failed => NativeScanStatus::Failed,
        };
        let stage = match progress.current_stage {
            None => NativeScanStage::None,
            Some(ScanStage::LargeFiles) => NativeScanStage::LargeFiles,
            Some(ScanStage::Downloads) => NativeScanStage::Downloads,
            Some(ScanStage::DuplicateCandidates) => NativeScanStage::DuplicateCandidates,
            Some(ScanStage::DuplicateVerification) => NativeScanStage::DuplicateVerification,
        };
        Ok(NativeProgressSnapshot {
            run_id: progress.run_id,
            status,
            stage,
            completed_stages: u32::from(progress.completed_stages),
            total_stages: u32::from(progress.total_stages),
            processed_operations: progress.processed_items,
            total_operations: progress.total_items,
        })
    }

    /// Removes the public handle and requests cancellation of any active work.
    ///
    /// A worker that already cloned the session remains safe and observes the
    /// cancellation flag at its next checkpoint. Repeated destroy calls fail
    /// with InvalidHandle rather than silently succeeding.
    pub fn destroy(&self, handle: u64) -> Result<(), NativeStatusCode> {
        if handle == 0 {
            return Err(NativeStatusCode::InvalidHandle);
        }
        let session = self
            .lock_state()
            .sessions
            .remove(&handle)
            .ok_or(NativeStatusCode::InvalidHandle)?;
        session.request_cancel();
        Ok(())
    }

    /// Number of currently registered public handles. Intended for diagnostics
    /// and tests, not as a synchronization primitive.
    pub fn active_session_count(&self) -> usize {
        self.lock_state().sessions.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scan_lifecycle::ScanError;

    #[test]
    fn creates_unique_nonzero_handles_and_running_progress() {
        let registry = NativeSessionRegistry::default();
        let first = registry.create_session();
        let second = registry.create_session();

        assert_ne!(first, 0);
        assert_ne!(second, 0);
        assert_ne!(first, second);
        assert_eq!(registry.active_session_count(), 2);

        let progress = registry.progress(first).unwrap();
        assert_eq!(progress.status, NativeScanStatus::Running);
        assert_eq!(progress.stage, NativeScanStage::None);
        assert_eq!(progress.completed_stages, 0);
        assert_eq!(progress.total_stages, 4);
    }

    #[test]
    fn verification_session_starts_at_the_duplicate_verification_stage() {
        let registry = NativeSessionRegistry::default();
        let handle = registry.create_verification_session();
        let session = registry.session(handle).unwrap();

        let progress = session.progress();
        assert_eq!(progress.completed_stages, 3);
        assert_eq!(progress.total_stages, 4);

        session
            .run_stage(ScanStage::DuplicateVerification, || ())
            .unwrap();
        session.finish().unwrap();
        assert_eq!(
            registry.progress(handle).unwrap().status,
            NativeScanStatus::Completed
        );
    }

    #[test]
    fn cancellation_is_visible_and_handle_remains_valid_until_destroyed() {
        let registry = NativeSessionRegistry::default();
        let handle = registry.create_session();

        registry.cancel(handle).unwrap();
        assert_eq!(
            registry.progress(handle).unwrap().status,
            NativeScanStatus::Cancelling
        );
        assert_eq!(
            registry
                .session(handle)
                .unwrap()
                .run_stage(ScanStage::LargeFiles, || ()),
            Err(ScanError::Cancelled)
        );
        assert_eq!(
            registry.progress(handle).unwrap().status,
            NativeScanStatus::Cancelled
        );
        assert_eq!(registry.active_session_count(), 1);
    }

    #[test]
    fn destroy_cancels_worker_clone_and_invalidates_public_handle() {
        let registry = NativeSessionRegistry::default();
        let handle = registry.create_session();
        let worker = registry.session(handle).unwrap();

        registry.destroy(handle).unwrap();

        assert!(worker.is_cancelled());
        assert_eq!(
            registry.session(handle).err(),
            Some(NativeStatusCode::InvalidHandle)
        );
        assert_eq!(
            registry.progress(handle),
            Err(NativeStatusCode::InvalidHandle)
        );
        assert_eq!(
            registry.destroy(handle),
            Err(NativeStatusCode::InvalidHandle)
        );
        assert_eq!(registry.active_session_count(), 0);
    }

    #[test]
    fn rejects_zero_and_unknown_handles() {
        let registry = NativeSessionRegistry::default();
        assert_eq!(registry.cancel(0), Err(NativeStatusCode::InvalidHandle));
        assert_eq!(registry.progress(99), Err(NativeStatusCode::InvalidHandle));
        assert_eq!(registry.destroy(0), Err(NativeStatusCode::InvalidHandle));
    }

    #[test]
    fn progress_maps_active_stage_and_completed_state() {
        let registry = NativeSessionRegistry::default();
        let handle = registry.create_session();
        let session = registry.session(handle).unwrap();

        session
            .run_stage(ScanStage::LargeFiles, || {
                let progress = registry.progress(handle).unwrap();
                assert_eq!(progress.stage, NativeScanStage::LargeFiles);
                assert_eq!(progress.status, NativeScanStatus::Running);
            })
            .unwrap();

        for stage in [
            ScanStage::Downloads,
            ScanStage::DuplicateCandidates,
            ScanStage::DuplicateVerification,
        ] {
            session.run_stage(stage, || ()).unwrap();
        }
        session.finish().unwrap();

        let progress = registry.progress(handle).unwrap();
        assert_eq!(progress.status, NativeScanStatus::Completed);
        assert_eq!(progress.stage, NativeScanStage::None);
        assert_eq!(progress.completed_stages, 4);
    }

    #[test]
    fn concurrent_handle_operations_do_not_expose_raw_pointers() {
        let registry = Arc::new(NativeSessionRegistry::default());
        let handle = registry.create_session();
        let worker_registry = Arc::clone(&registry);

        let worker = std::thread::spawn(move || {
            for _ in 0..100 {
                let _ = worker_registry.progress(handle);
            }
        });
        registry.cancel(handle).unwrap();
        worker.join().unwrap();
        registry.destroy(handle).unwrap();
        assert_eq!(registry.active_session_count(), 0);
    }
}
