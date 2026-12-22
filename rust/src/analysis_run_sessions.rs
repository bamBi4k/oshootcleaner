//! Opaque native handles for complete Analysis screen runs.
use crate::analysis_run::{AnalysisRunCoordinator, AnalysisRunSession};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AnalysisRunRegistryError {
    InvalidHandle,
}

#[derive(Default)]
pub struct AnalysisRunRegistry {
    coordinator: AnalysisRunCoordinator,
    sessions: Mutex<HashMap<u64, Arc<AnalysisRunSession>>>,
    next_handle: Mutex<u64>,
}

impl AnalysisRunRegistry {
    pub fn create(&self) -> u64 {
        let session = self.coordinator.start();
        let mut next = self.next_handle.lock().unwrap_or_else(|p| p.into_inner());
        let mut sessions = self.sessions.lock().unwrap_or_else(|p| p.into_inner());
        let handle = loop {
            *next = next.wrapping_add(1);
            if *next != 0 && !sessions.contains_key(&*next) {
                break *next;
            }
        };
        sessions.insert(handle, session);
        handle
    }

    pub fn session(
        &self,
        handle: u64,
    ) -> Result<Arc<AnalysisRunSession>, AnalysisRunRegistryError> {
        if handle == 0 {
            return Err(AnalysisRunRegistryError::InvalidHandle);
        }
        self.sessions
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .get(&handle)
            .cloned()
            .ok_or(AnalysisRunRegistryError::InvalidHandle)
    }

    pub fn cancel(&self, handle: u64) -> Result<(), AnalysisRunRegistryError> {
        self.session(handle)?.request_cancel();
        Ok(())
    }

    pub fn progress(
        &self,
        handle: u64,
    ) -> Result<crate::analysis_run::AnalysisRunProgress, AnalysisRunRegistryError> {
        Ok(self.session(handle)?.progress())
    }

    pub fn destroy(&self, handle: u64) -> Result<(), AnalysisRunRegistryError> {
        if handle == 0 {
            return Err(AnalysisRunRegistryError::InvalidHandle);
        }
        let session = self
            .sessions
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .remove(&handle)
            .ok_or(AnalysisRunRegistryError::InvalidHandle)?;
        session.request_cancel();
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::analysis_run::{AnalysisRunStatus, AnalysisStage};

    #[test]
    fn registry_handles_are_opaque_and_destroy_cancels_worker_clone() {
        let registry = AnalysisRunRegistry::default();
        let handle = registry.create();
        assert_ne!(handle, 0);
        let worker = registry.session(handle).unwrap();
        registry.destroy(handle).unwrap();
        assert!(worker.is_cancelled());
        assert_eq!(
            registry.progress(handle),
            Err(AnalysisRunRegistryError::InvalidHandle)
        );
        assert_eq!(worker.progress().status, AnalysisRunStatus::Cancelling);
    }

    #[test]
    fn cancellation_and_progress_are_visible_through_registry() {
        let registry = AnalysisRunRegistry::default();
        let handle = registry.create();
        registry
            .session(handle)
            .unwrap()
            .begin_stage(AnalysisStage::OwnCache)
            .unwrap();
        registry.cancel(handle).unwrap();
        assert_eq!(
            registry.progress(handle).unwrap().status,
            AnalysisRunStatus::Cancelling
        );
    }

    #[test]
    fn zero_and_unknown_handles_are_rejected() {
        let registry = AnalysisRunRegistry::default();
        assert_eq!(
            registry.session(0).err(),
            Some(AnalysisRunRegistryError::InvalidHandle)
        );
        assert_eq!(
            registry.cancel(u64::MAX),
            Err(AnalysisRunRegistryError::InvalidHandle)
        );
        assert_eq!(
            registry.destroy(0),
            Err(AnalysisRunRegistryError::InvalidHandle)
        );
    }
}
