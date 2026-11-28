use super::GraphExecution;
use crate::task::context::ReduceSource;
use crate::task::durable::envelope::Envelope;
use crate::task::entry::{StoredOutcome, StoredResult};
use crate::task::graph::{tally, ChildFailureClass};
use crate::task::storage::{StoredGraphChild, TaskStoreError};
use crate::task::{ChildOutcomeOf, MapReport, NormalTask, TaskControlError, TaskFuture, TaskMode};
use std::marker::PhantomData;
use std::sync::Arc;

mod page;

impl GraphExecution {
    pub(crate) fn source<C: NormalTask>(
        self: Arc<Self>,
    ) -> Arc<dyn ReduceSource<ChildOutcomeOf<C>>> {
        Arc::new(Source::<C> {
            root: self,
            children: tokio::sync::Mutex::new(page::Children::default()),
            marker: PhantomData,
        })
    }

    pub(super) async fn report(&self) -> Result<MapReport, TaskStoreError> {
        let mut report = MapReport::default();
        let mut children = page::Children::default();
        while let Some(child) = children.next(self).await? {
            let wire = child
                .task
                .result
                .as_ref()
                .ok_or_else(|| self.fail(TaskStoreError::CorruptRecord))?;
            let stored: StoredResult = crate::task::codec::decode_bounded(wire)
                .map_err(|_| self.fail(TaskStoreError::CorruptRecord))?;
            if stored.kind != self.child.declaration.kind
                || stored.version != self.child.declaration.version
            {
                return Err(self.fail(TaskStoreError::CorruptRecord));
            }
            let failure = match stored.outcome {
                StoredOutcome::FailedBusiness(_) | StoredOutcome::RetryExhausted { .. } => {
                    ChildFailureClass::Business
                }
                _ => ChildFailureClass::Transport,
            };
            if !tally(&mut report, child.task.status, failure) {
                return Err(self.fail(TaskStoreError::CorruptRecord));
            }
            report.accepted += 1;
            report.attempts = report
                .attempts
                .checked_add(attempts(&child)?)
                .ok_or_else(|| self.fail(TaskStoreError::CorruptRecord))?;
        }
        Ok(report)
    }
}

struct Source<C> {
    root: Arc<GraphExecution>,
    children: tokio::sync::Mutex<page::Children>,
    marker: PhantomData<C>,
}

impl<C: NormalTask> ReduceSource<ChildOutcomeOf<C>> for Source<C> {
    fn next(&self) -> TaskFuture<'_, Result<Option<ChildOutcomeOf<C>>, TaskControlError>> {
        Box::pin(async move {
            let mut children = self.children.lock().await;
            let Some(child) = children
                .next(&self.root)
                .await
                .map_err(TaskControlError::Storage)?
            else {
                return Ok(None);
            };
            let wire = child.task.result.as_ref().ok_or_else(|| {
                TaskControlError::Storage(self.root.fail(TaskStoreError::CorruptRecord))
            })?;
            let outcome = crate::task::graph::result::decode::<C>(wire).map_err(|_| {
                TaskControlError::Storage(self.root.fail(TaskStoreError::CorruptRecord))
            })?;
            let attempts = attempts(&child)
                .map_err(|error| TaskControlError::Storage(self.root.fail(error)))?;
            Ok(Some(crate::task::MapChildOutcome {
                child_key: child.key,
                attempts,
                outcome: Arc::new(outcome),
            }))
        })
    }
}

fn attempts(child: &StoredGraphChild) -> Result<u32, TaskStoreError> {
    let envelope = Envelope::decode(&child.task.admission.input)?;
    if envelope.mode != TaskMode::Normal {
        return Err(TaskStoreError::CorruptRecord);
    }
    Ok(envelope.attempt + u32::from(envelope.started))
}
