//! Thread-safe scan lifecycle primitives.
//!
//! The Android host owns scheduling and framework I/O. This module provides
//! deterministic run identity, cancellation checkpoints, ordered stage progress,
//! and a guard against accepting results from superseded scans.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};

pub const TOTAL_SCAN_STAGES: u8 = 4;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ScanStage {
    LargeFiles,
    Downloads,
    DuplicateCandidates,
    DuplicateVerification,
}

impl ScanStage {
    const fn index(self) -> u8 {
        match self {
            Self::LargeFiles => 0,
            Self::Downloads => 1,
            Self::DuplicateCandidates => 2,
            Self::DuplicateVerification => 3,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ScanStatus {
    Running,
    Cancelling,
    Cancelled,
    Completed,
    Failed,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ScanProgress {
    pub run_id: u64,
    pub status: ScanStatus,
    pub current_stage: Option<ScanStage>,
    pub completed_stages: u8,
    pub total_stages: u8,
    /// Number of items completed in the active stage.
    pub processed_items: u64,
    /// Number of items expected in the active stage, when known.
    pub total_items: u64,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ScanError {
    Cancelled,
    InvalidTransition,
}

#[derive(Clone)]
pub struct ScanSession {
    run_id: u64,
    cancellation: Arc<AtomicBool>,
    progress: Arc<Mutex<ScanProgress>>,
}

impl ScanSession {
    pub fn new(run_id: u64) -> Self {
        Self::with_completed_stages(run_id, 0)
    }

    /// Creates a session for content verification after Kotlin has completed
    /// the MediaStore query, filtering, and candidate preparation stages.
    pub fn new_for_duplicate_verification(run_id: u64) -> Self {
        Self::with_completed_stages(run_id, 3)
    }

    fn with_completed_stages(run_id: u64, completed_stages: u8) -> Self {
        Self {
            run_id,
            cancellation: Arc::new(AtomicBool::new(false)),
            progress: Arc::new(Mutex::new(ScanProgress {
                run_id,
                status: ScanStatus::Running,
                current_stage: None,
                completed_stages,
                total_stages: TOTAL_SCAN_STAGES,
                processed_items: 0,
                total_items: 0,
            })),
        }
    }

    /// Returns the stable ID assigned to this scan session.
    ///
    /// The Android host can compare it with the coordinator's current run ID
    /// before publishing results or updating persistent state.
    #[inline]
    pub fn run_id(&self) -> u64 {
        self.run_id
    }

    fn lock_progress(&self) -> MutexGuard<'_, ScanProgress> {
        self.progress
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    pub fn progress(&self) -> ScanProgress {
        self.lock_progress().clone()
    }

    pub fn is_cancelled(&self) -> bool {
        self.cancellation.load(Ordering::Acquire)
    }

    /// Requests cancellation. The active item may finish before the next checkpoint.
    pub fn request_cancel(&self) {
        self.cancellation.store(true, Ordering::Release);
        let mut progress = self.lock_progress();
        if progress.status == ScanStatus::Running {
            progress.status = ScanStatus::Cancelling;
        }
    }

    /// Updates item-level progress and observes cancellation between items.
    ///
    /// Call only from the currently active stage. The processed count must be
    /// monotonic and must not exceed the total when the total is known.
    pub fn checkpoint(
        &self,
        stage: ScanStage,
        processed_items: u64,
        total_items: u64,
    ) -> Result<(), ScanError> {
        let mut progress = self.lock_progress();
        if self.is_cancelled() {
            progress.status = ScanStatus::Cancelled;
            progress.current_stage = None;
            return Err(ScanError::Cancelled);
        }
        if progress.status != ScanStatus::Running
            || progress.current_stage != Some(stage)
            || processed_items < progress.processed_items
            || (total_items != 0 && processed_items > total_items)
        {
            return Err(ScanError::InvalidTransition);
        }
        progress.processed_items = processed_items;
        progress.total_items = total_items;
        Ok(())
    }

    /// Runs one ordered stage, checking cancellation before and after it.
    pub fn run_stage<T>(
        &self,
        stage: ScanStage,
        operation: impl FnOnce() -> T,
    ) -> Result<T, ScanError> {
        {
            let mut progress = self.lock_progress();
            if self.is_cancelled() {
                progress.status = ScanStatus::Cancelled;
                progress.current_stage = None;
                return Err(ScanError::Cancelled);
            }
            if progress.status != ScanStatus::Running || progress.completed_stages != stage.index()
            {
                return Err(ScanError::InvalidTransition);
            }
            progress.current_stage = Some(stage);
            progress.processed_items = 0;
            progress.total_items = 0;
        }

        let result = operation();

        let mut progress = self.lock_progress();
        if self.is_cancelled() {
            progress.status = ScanStatus::Cancelled;
            progress.current_stage = None;
            return Err(ScanError::Cancelled);
        }
        if progress.status != ScanStatus::Running || progress.current_stage != Some(stage) {
            return Err(ScanError::InvalidTransition);
        }
        progress.completed_stages += 1;
        progress.current_stage = None;
        progress.processed_items = 0;
        progress.total_items = 0;
        Ok(result)
    }

    pub fn finish(&self) -> Result<(), ScanError> {
        let mut progress = self.lock_progress();
        if self.is_cancelled() {
            progress.status = ScanStatus::Cancelled;
            progress.current_stage = None;
            return Err(ScanError::Cancelled);
        }
        if progress.status != ScanStatus::Running
            || progress.completed_stages != TOTAL_SCAN_STAGES
            || progress.current_stage.is_some()
        {
            return Err(ScanError::InvalidTransition);
        }
        progress.status = ScanStatus::Completed;
        Ok(())
    }

    pub fn fail(&self) {
        let mut progress = self.lock_progress();
        if !matches!(
            progress.status,
            ScanStatus::Completed | ScanStatus::Cancelled
        ) {
            progress.status = ScanStatus::Failed;
            progress.current_stage = None;
        }
    }
}

/// Issues monotonically increasing IDs so callers can reject stale results.
#[derive(Debug, Default)]
pub struct ScanCoordinator {
    latest_run_id: AtomicU64,
}

impl ScanCoordinator {
    pub fn start(&self) -> ScanSession {
        let run_id = self.latest_run_id.fetch_add(1, Ordering::AcqRel) + 1;
        ScanSession::new(run_id)
    }

    pub fn start_for_duplicate_verification(&self) -> ScanSession {
        let run_id = self.latest_run_id.fetch_add(1, Ordering::AcqRel) + 1;
        ScanSession::new_for_duplicate_verification(run_id)
    }

    #[inline]
    pub fn is_current(&self, run_id: u64) -> bool {
        self.latest_run_id.load(Ordering::Acquire) == run_id
    }

    #[inline]
    pub fn latest_run_id(&self) -> u64 {
        self.latest_run_id.load(Ordering::Acquire)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn session_exposes_its_stable_run_id() {
        let session = ScanSession::new(42);
        assert_eq!(session.run_id(), 42);
        assert_eq!(session.progress().run_id, session.run_id());
    }

    #[test]
    fn progresses_only_in_declared_stage_order() {
        let session = ScanSession::new(7);
        assert_eq!(
            session.run_stage(ScanStage::Downloads, || ()),
            Err(ScanError::InvalidTransition)
        );

        for stage in [
            ScanStage::LargeFiles,
            ScanStage::Downloads,
            ScanStage::DuplicateCandidates,
            ScanStage::DuplicateVerification,
        ] {
            session.run_stage(stage, || ()).unwrap();
        }
        session.finish().unwrap();

        let progress = session.progress();
        assert_eq!(progress.status, ScanStatus::Completed);
        assert_eq!(progress.completed_stages, TOTAL_SCAN_STAGES);
        assert_eq!(progress.run_id, 7);
        assert_eq!(progress.current_stage, None);
        assert_eq!(progress.processed_items, 0);
        assert_eq!(progress.total_items, 0);
    }

    #[test]
    fn cancellation_before_a_stage_prevents_its_operation() {
        let session = ScanSession::new(1);
        session.request_cancel();
        let mut called = false;

        assert_eq!(
            session.run_stage(ScanStage::LargeFiles, || called = true),
            Err(ScanError::Cancelled)
        );
        assert!(!called);
        assert_eq!(session.progress().status, ScanStatus::Cancelled);
    }

    #[test]
    fn cancellation_during_a_stage_discards_its_result() {
        let session = ScanSession::new(2);
        let worker_session = session.clone();

        let result = session.run_stage(ScanStage::LargeFiles, || {
            worker_session.request_cancel();
            42
        });

        assert_eq!(result, Err(ScanError::Cancelled));
        assert_eq!(session.progress().completed_stages, 0);
        assert_eq!(session.progress().status, ScanStatus::Cancelled);
    }

    #[test]
    fn checkpoint_tracks_items_and_rejects_regression() {
        let session = ScanSession::new(4);
        session
            .run_stage(ScanStage::LargeFiles, || {
                session.checkpoint(ScanStage::LargeFiles, 2, 5).unwrap();
                assert_eq!(session.progress().processed_items, 2);
                assert_eq!(
                    session.checkpoint(ScanStage::LargeFiles, 1, 5),
                    Err(ScanError::InvalidTransition)
                );
            })
            .unwrap();
    }

    #[test]
    fn checkpoint_observes_cancellation() {
        let session = ScanSession::new(5);
        let worker = session.clone();
        let result = session.run_stage(ScanStage::LargeFiles, || {
            worker.request_cancel();
            worker.checkpoint(ScanStage::LargeFiles, 1, 3)
        });
        assert_eq!(result, Err(ScanError::Cancelled));
        assert_eq!(session.progress().status, ScanStatus::Cancelled);
    }

    #[test]
    fn coordinator_marks_previous_runs_as_stale() {
        let coordinator = ScanCoordinator::default();
        let first = coordinator.start();
        let second = coordinator.start();

        assert!(!coordinator.is_current(first.progress().run_id));
        assert!(coordinator.is_current(second.progress().run_id));
        assert_eq!(coordinator.latest_run_id(), 2);
    }

    #[test]
    fn incomplete_scan_cannot_be_marked_completed() {
        let session = ScanSession::new(3);
        assert_eq!(session.finish(), Err(ScanError::InvalidTransition));
        assert_eq!(session.progress().status, ScanStatus::Running);
    }
}
