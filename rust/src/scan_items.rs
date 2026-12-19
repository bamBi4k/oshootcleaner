//! Per-item processing with cancellation checkpoints and partial failure reporting.
//!
//! The caller owns I/O and chooses the item operation. Failed items are
//! collected without discarding successful items; cancellation aborts the
//! active stage and does not return a publishable partial batch.

use crate::scan_lifecycle::{ScanError, ScanSession, ScanStage};

#[derive(Debug, Eq, PartialEq)]
pub struct ItemFailure<E> {
    pub index: usize,
    pub error: E,
}

#[derive(Debug, Eq, PartialEq)]
pub struct ItemBatchResult<T, E> {
    pub successful_items: Vec<T>,
    pub failures: Vec<ItemFailure<E>>,
    pub processed_items: u64,
}

impl<T, E> ItemBatchResult<T, E> {
    pub fn failed_item_count(&self) -> u64 {
        self.failures.len() as u64
    }

    pub fn is_complete(&self) -> bool {
        self.failures.is_empty()
    }
}

/// Processes a stage item by item.
///
/// The iterator is collected first so progress has a stable total. The
/// operation is called once per item. An operation error is recorded and
/// processing continues; cancellation is checked before and after each item.
/// A cancelled stage returns ScanError::Cancelled, not a partial batch.
pub fn process_items<I, T, O, E, F>(
    session: &ScanSession,
    stage: ScanStage,
    items: I,
    mut process: F,
) -> Result<ItemBatchResult<O, E>, ScanError>
where
    I: IntoIterator<Item = T>,
    I::IntoIter: ExactSizeIterator,
    F: FnMut(T) -> Result<O, E>,
{
    let items = items.into_iter();
    let total_items = items.len() as u64;

    let batch = session.run_stage(stage, || {
        let mut successful_items = Vec::with_capacity(items.len());
        let mut failures = Vec::new();
        let mut processed_items = 0u64;

        for (index, item) in items.into_iter().enumerate() {
            session.checkpoint(stage, processed_items, total_items)?;
            match process(item) {
                Ok(value) => successful_items.push(value),
                Err(error) => failures.push(ItemFailure { index, error }),
            }
            processed_items += 1;
            session.checkpoint(stage, processed_items, total_items)?;
        }

        Ok(ItemBatchResult {
            successful_items,
            failures,
            processed_items,
        })
    })??;

    Ok(batch)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scan_lifecycle::{ScanCoordinator, ScanStatus};

    #[test]
    fn keeps_successes_and_records_individual_failures() {
        let coordinator = ScanCoordinator::default();
        let session = coordinator.start();

        let result = process_items(&session, ScanStage::LargeFiles, [2, 0, 3, 0, 5], |value| {
            if value == 0 {
                Err("unreadable")
            } else {
                Ok(value * 2)
            }
        })
        .unwrap();

        assert_eq!(result.successful_items, vec![4, 6, 10]);
        assert_eq!(result.failures.len(), 2);
        assert_eq!(
            result.failures[0],
            ItemFailure {
                index: 1,
                error: "unreadable"
            }
        );
        assert_eq!(
            result.failures[1],
            ItemFailure {
                index: 3,
                error: "unreadable"
            }
        );
        assert_eq!(result.processed_items, 5);
        assert_eq!(result.failed_item_count(), 2);
        assert!(!result.is_complete());
        assert_eq!(session.progress().status, ScanStatus::Running);
        assert_eq!(session.progress().completed_stages, 1);
    }

    #[test]
    fn empty_batch_completes_stage_without_errors() {
        let session = ScanSession::new(1);
        let result = process_items(
            &session,
            ScanStage::LargeFiles,
            Vec::<u8>::new(),
            Ok::<u8, ()>,
        )
        .unwrap();

        assert!(result.successful_items.is_empty());
        assert!(result.failures.is_empty());
        assert_eq!(result.processed_items, 0);
        assert!(result.is_complete());
    }

    #[test]
    fn cancellation_during_item_does_not_return_partial_batch() {
        let session = ScanSession::new(2);
        let worker = session.clone();

        let result = process_items(&session, ScanStage::LargeFiles, [1, 2, 3], move |value| {
            if value == 2 {
                worker.request_cancel();
            }
            Ok::<u8, ()>(value)
        });

        assert_eq!(result, Err(ScanError::Cancelled));
        assert_eq!(session.progress().status, ScanStatus::Cancelled);
        assert_eq!(session.progress().completed_stages, 0);
    }

    #[test]
    fn progress_reports_current_item_count_during_processing() {
        let session = ScanSession::new(3);
        let observer = session.clone();
        let result = process_items(
            &session,
            ScanStage::LargeFiles,
            [10, 20, 30],
            move |value| {
                if value == 20 {
                    let progress = observer.progress();
                    assert_eq!(progress.processed_items, 1);
                    assert_eq!(progress.total_items, 3);
                    assert_eq!(progress.current_stage, Some(ScanStage::LargeFiles));
                }
                Ok::<u8, ()>(value)
            },
        )
        .unwrap();

        assert_eq!(result.processed_items, 3);
        assert_eq!(session.progress().completed_stages, 1);
    }
}
