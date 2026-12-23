//! Lifecycle for the complete Analysis screen run.
//!
//! This is deliberately separate from `scan_lifecycle::ScanSession`, whose
//! four stages are part of the existing duplicate-verification contract.
//! The Android adapter owns framework queries and invokes begin/complete at
//! each boundary. Cancellation is cooperative: an in-flight synchronous
//! Android query may finish, but no subsequent stage may begin.
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};

pub const TOTAL_ANALYSIS_STAGES: u8 = 6;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AnalysisStage {
    OwnCache,
    LargeFiles,
    Downloads,
    Duplicates,
    UnusedApps,
    ForeignCaches,
}

impl AnalysisStage {
    const fn index(self) -> u8 {
        match self {
            Self::OwnCache => 0,
            Self::LargeFiles => 1,
            Self::Downloads => 2,
            Self::Duplicates => 3,
            Self::UnusedApps => 4,
            Self::ForeignCaches => 5,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AnalysisRunStatus {
    Running,
    Cancelling,
    Cancelled,
    Completed,
    Failed,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AnalysisRunError {
    Cancelled,
    InvalidTransition,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AnalysisRunProgress {
    pub run_id: u64,
    pub status: AnalysisRunStatus,
    pub current_stage: Option<AnalysisStage>,
    pub completed_stages: u8,
    pub total_stages: u8,
}

pub struct AnalysisRunSession {
    run_id: u64,
    cancellation: AtomicBool,
    progress: Mutex<AnalysisRunProgress>,
}

impl AnalysisRunSession {
    fn new(run_id: u64) -> Self {
        Self {
            run_id,
            cancellation: AtomicBool::new(false),
            progress: Mutex::new(AnalysisRunProgress {
                run_id,
                status: AnalysisRunStatus::Running,
                current_stage: None,
                completed_stages: 0,
                total_stages: TOTAL_ANALYSIS_STAGES,
            }),
        }
    }

    fn lock_progress(&self) -> MutexGuard<'_, AnalysisRunProgress> {
        self.progress
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    pub fn run_id(&self) -> u64 {
        self.run_id
    }

    pub fn progress(&self) -> AnalysisRunProgress {
        self.lock_progress().clone()
    }

    pub fn is_cancelled(&self) -> bool {
        self.cancellation.load(Ordering::Acquire)
    }

    pub fn request_cancel(&self) {
        self.cancellation.store(true, Ordering::Release);
        let mut progress = self.lock_progress();
        if progress.status == AnalysisRunStatus::Running {
            progress.status = AnalysisRunStatus::Cancelling;
        }
    }

    /// Marks the next expected stage active. Must be called before Android work.
    pub fn begin_stage(&self, stage: AnalysisStage) -> Result<(), AnalysisRunError> {
        let mut progress = self.lock_progress();
        if self.is_cancelled() {
            progress.status = AnalysisRunStatus::Cancelled;
            progress.current_stage = None;
            return Err(AnalysisRunError::Cancelled);
        }
        if progress.status != AnalysisRunStatus::Running
            || progress.current_stage.is_some()
            || progress.completed_stages != stage.index()
        {
            return Err(AnalysisRunError::InvalidTransition);
        }
        progress.current_stage = Some(stage);
        Ok(())
    }

    /// Commits a stage boundary after its Android-owned operation returns.
    pub fn complete_stage(&self, stage: AnalysisStage) -> Result<(), AnalysisRunError> {
        let mut progress = self.lock_progress();
        if self.is_cancelled() {
            progress.status = AnalysisRunStatus::Cancelled;
            progress.current_stage = None;
            return Err(AnalysisRunError::Cancelled);
        }
        if progress.status != AnalysisRunStatus::Running || progress.current_stage != Some(stage) {
            return Err(AnalysisRunError::InvalidTransition);
        }
        progress.completed_stages += 1;
        progress.current_stage = None;
        Ok(())
    }

    pub fn finish(&self) -> Result<(), AnalysisRunError> {
        let mut progress = self.lock_progress();
        if self.is_cancelled() {
            progress.status = AnalysisRunStatus::Cancelled;
            progress.current_stage = None;
            return Err(AnalysisRunError::Cancelled);
        }
        if progress.status != AnalysisRunStatus::Running
            || progress.completed_stages != TOTAL_ANALYSIS_STAGES
            || progress.current_stage.is_some()
        {
            return Err(AnalysisRunError::InvalidTransition);
        }
        progress.status = AnalysisRunStatus::Completed;
        Ok(())
    }

    pub fn fail(&self) {
        let mut progress = self.lock_progress();
        if progress.status == AnalysisRunStatus::Running
            || progress.status == AnalysisRunStatus::Cancelling
        {
            progress.status = if self.is_cancelled() {
                AnalysisRunStatus::Cancelled
            } else {
                AnalysisRunStatus::Failed
            };
        }
        progress.current_stage = None;
    }
}

#[derive(Default)]
pub struct AnalysisRunCoordinator {
    next_run_id: AtomicU64,
}

impl AnalysisRunCoordinator {
    pub fn start(&self) -> Arc<AnalysisRunSession> {
        let run_id = self
            .next_run_id
            .fetch_add(1, Ordering::Relaxed)
            .wrapping_add(1);
        Arc::new(AnalysisRunSession::new(run_id))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn complete_all(session: &AnalysisRunSession) {
        for stage in [
            AnalysisStage::OwnCache,
            AnalysisStage::LargeFiles,
            AnalysisStage::Downloads,
            AnalysisStage::Duplicates,
            AnalysisStage::UnusedApps,
            AnalysisStage::ForeignCaches,
        ] {
            session.begin_stage(stage).unwrap();
            session.complete_stage(stage).unwrap();
        }
    }

    #[test]
    fn full_analysis_run_requires_all_six_stages_in_order() {
        let coordinator = AnalysisRunCoordinator::default();
        let session = coordinator.start();
        assert_eq!(session.progress().total_stages, 6);
        assert_eq!(
            session.begin_stage(AnalysisStage::LargeFiles),
            Err(AnalysisRunError::InvalidTransition)
        );
        complete_all(&session);
        session.finish().unwrap();
        assert_eq!(session.progress().status, AnalysisRunStatus::Completed);
        assert_eq!(session.progress().completed_stages, 6);
    }

    #[test]
    fn cancellation_prevents_the_next_stage_from_starting() {
        let session = AnalysisRunCoordinator::default().start();
        session.begin_stage(AnalysisStage::OwnCache).unwrap();
        session.complete_stage(AnalysisStage::OwnCache).unwrap();
        session.request_cancel();
        assert_eq!(
            session.begin_stage(AnalysisStage::LargeFiles),
            Err(AnalysisRunError::Cancelled)
        );
        assert_eq!(session.progress().status, AnalysisRunStatus::Cancelled);
        assert_eq!(session.progress().completed_stages, 1);
    }

    #[test]
    fn cancellation_during_a_stage_prevents_stage_commit() {
        let session = AnalysisRunCoordinator::default().start();
        session.begin_stage(AnalysisStage::OwnCache).unwrap();
        session.request_cancel();
        assert_eq!(
            session.complete_stage(AnalysisStage::OwnCache),
            Err(AnalysisRunError::Cancelled)
        );
        assert_eq!(session.progress().completed_stages, 0);
        assert_eq!(session.progress().status, AnalysisRunStatus::Cancelled);
    }

    #[test]
    fn cannot_complete_a_different_or_unstarted_stage() {
        let session = AnalysisRunCoordinator::default().start();
        assert_eq!(
            session.complete_stage(AnalysisStage::OwnCache),
            Err(AnalysisRunError::InvalidTransition)
        );
        session.begin_stage(AnalysisStage::OwnCache).unwrap();
        assert_eq!(
            session.complete_stage(AnalysisStage::Downloads),
            Err(AnalysisRunError::InvalidTransition)
        );
        assert_eq!(session.progress().completed_stages, 0);
    }

    #[test]
    fn incomplete_run_cannot_finish_and_failure_is_terminal() {
        let session = AnalysisRunCoordinator::default().start();
        assert_eq!(session.finish(), Err(AnalysisRunError::InvalidTransition));
        session.fail();
        assert_eq!(session.progress().status, AnalysisRunStatus::Failed);
        assert_eq!(
            session.begin_stage(AnalysisStage::OwnCache),
            Err(AnalysisRunError::InvalidTransition)
        );
    }

    #[test]
    fn coordinator_assigns_unique_nonzero_run_ids() {
        let coordinator = AnalysisRunCoordinator::default();
        let first = coordinator.start();
        let second = coordinator.start();
        assert_ne!(first.run_id(), 0);
        assert_ne!(first.run_id(), second.run_id());
    }
}
