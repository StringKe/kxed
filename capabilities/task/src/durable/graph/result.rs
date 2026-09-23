use super::GraphExecution;
use crate::context::ReduceSource;
use crate::durable::envelope::Envelope;
use crate::entry::{StoredOutcome, StoredResult};
use crate::graph::{tally, ChildFailureClass};
use crate::storage::{GraphChildrenQuery, StoredGraphChild, TaskStoreError};
use crate::{ChildOutcomeOf, MapReport, NormalTask, TaskControlError, TaskFuture, TaskMode};
use std::marker::PhantomData;
use std::sync::Arc;

impl GraphExecution {
    pub(crate) fn source<C: NormalTask>(
        self: Arc<Self>,
    ) -> Arc<dyn ReduceSource<ChildOutcomeOf<C>>> {
        Arc::new(Source::<C> {
            root: self,
            after: tokio::sync::Mutex::new(None),
            marker: PhantomData,
        })
    }

    async fn next_child(
        &self,
        after: Option<u32>,
    ) -> Result<Option<StoredGraphChild>, TaskStoreError> {
        let query = GraphChildrenQuery {
            root: self.lease.token,
            after,
            limit: 1,
        };
        let Some(mut page) = self
            .request(|| self.lease.store.graph_children(query))
            .await?
        else {
            self.lease.revoke();
            return Err(TaskStoreError::Unavailable);
        };
        let Some(child) = page.pop() else {
            return Ok(None);
        };
        if !page.is_empty()
            || child.ordinal != after.map_or(0, |ordinal| ordinal + 1)
            || !child.task.status.is_terminal()
            || child.task.admission.task_type != self.child.declaration
        {
            return Err(self.fail(TaskStoreError::CorruptRecord));
        }
        Ok(Some(child))
    }

    pub(super) async fn report(&self) -> Result<MapReport, TaskStoreError> {
        let mut report = MapReport::default();
        let mut after = None;
        while let Some(child) = self.next_child(after).await? {
            let wire = child
                .task
                .result
                .as_ref()
                .ok_or_else(|| self.fail(TaskStoreError::CorruptRecord))?;
            let stored: StoredResult =
                postcard::from_bytes(wire).map_err(|_| self.fail(TaskStoreError::CorruptRecord))?;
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
            tally(&mut report, child.task.status, failure);
            report.accepted += 1;
            report.attempts = report
                .attempts
                .checked_add(attempts(&child)?)
                .ok_or_else(|| self.fail(TaskStoreError::CorruptRecord))?;
            after = Some(child.ordinal);
        }
        Ok(report)
    }
}

struct Source<C> {
    root: Arc<GraphExecution>,
    after: tokio::sync::Mutex<Option<u32>>,
    marker: PhantomData<C>,
}

impl<C: NormalTask> ReduceSource<ChildOutcomeOf<C>> for Source<C> {
    fn next(&self) -> TaskFuture<'_, Result<Option<ChildOutcomeOf<C>>, TaskControlError>> {
        Box::pin(async move {
            let mut after = self.after.lock().await;
            let Some(child) = self
                .root
                .next_child(*after)
                .await
                .map_err(TaskControlError::Storage)?
            else {
                return Ok(None);
            };
            let wire = child.task.result.as_ref().ok_or_else(|| {
                TaskControlError::Storage(self.root.fail(TaskStoreError::CorruptRecord))
            })?;
            let outcome = crate::graph::result::decode::<C>(wire).map_err(|_| {
                TaskControlError::Storage(self.root.fail(TaskStoreError::CorruptRecord))
            })?;
            let attempts = attempts(&child)
                .map_err(|error| TaskControlError::Storage(self.root.fail(error)))?;
            *after = Some(child.ordinal);
            Ok(Some(crate::MapChildOutcome {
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
