use super::envelope::Envelope;
use super::ExecutionLease;
use crate::context::Cancellation;
use crate::metrics::StorageOperation;
use crate::registry::{ChildSpec, CronTarget};
use crate::runtime::RuntimeShared;
use crate::storage::{GraphDefinition, TaskStoreError};
use crate::{ChildKey, TaskContext, TaskFuture};
use kxed_core::audit::Actor;
use std::collections::HashSet;
use std::sync::{Arc, Mutex, OnceLock};
use tokio::time::Instant;

mod admission;
pub(crate) mod capacity;
mod completion;
mod driver;
mod result;
mod stages;

#[derive(Default)]
struct Emission {
    keys: HashSet<ChildKey>,
    sealed: bool,
    emitted: u32,
}

pub(crate) struct GraphExecution {
    shared: Arc<RuntimeShared>,
    lease: Arc<ExecutionLease>,
    signals: Arc<super::signals::Signals>,
    envelope: Envelope,
    target: CronTarget,
    child: ChildSpec,
    definition: OnceLock<GraphDefinition>,
    emission: tokio::sync::Mutex<Emission>,
    cancellation: Arc<Cancellation>,
    failure: Mutex<Option<TaskStoreError>>,
    memory: Mutex<Option<crate::capacity::ByteLease>>,
    actor: Actor,
}

pub(super) async fn run(
    shared: Arc<RuntimeShared>,
    target: CronTarget,
    envelope: Envelope,
    lease: Arc<ExecutionLease>,
    signals: Arc<super::signals::Signals>,
    memory: crate::capacity::ByteLease,
    actor: Actor,
) -> Result<super::job::Ran, TaskStoreError> {
    let child = target
        .runner
        .child_spec()
        .ok_or(TaskStoreError::CorruptRecord)?;
    let root = Arc::new(GraphExecution {
        shared,
        lease,
        signals,
        envelope,
        target,
        child,
        definition: OnceLock::new(),
        emission: tokio::sync::Mutex::new(Emission::default()),
        cancellation: Arc::new(Cancellation::default()),
        failure: Mutex::new(None),
        memory: Mutex::new(Some(memory)),
        actor,
    });
    driver::run(root).await
}

impl GraphExecution {
    fn context(&self) -> TaskContext {
        TaskContext {
            id: self.lease.token.id,
            attempt: self.envelope.attempt,
            mode: self.envelope.mode,
            origin: self.envelope.origin.clone(),
            deadline: self.envelope.deadline,
            cancellation: self.cancellation.clone(),
            idempotency_key: self.envelope.idempotency_key.clone(),
            app: self.shared.app.clone(),
            actor: self.actor.clone(),
        }
    }

    fn definition(&self) -> Result<&GraphDefinition, TaskStoreError> {
        self.definition.get().ok_or(TaskStoreError::CorruptRecord)
    }

    fn fail(&self, error: TaskStoreError) -> TaskStoreError {
        *self
            .failure
            .lock()
            .unwrap_or_else(|error| error.into_inner()) = Some(error);
        self.lease.revoke();
        error
    }

    async fn request<'a, T>(
        &'a self,
        mut request: impl FnMut() -> TaskFuture<'a, Result<T, TaskStoreError>>,
    ) -> Result<T, TaskStoreError> {
        loop {
            if !self.lease.is_live() {
                return Err(TaskStoreError::Unavailable);
            }
            let deadline = self
                .lease
                .valid_until()
                .min(Instant::now() + self.shared.settings.control_deadline);
            let result = tokio::time::timeout_at(deadline, request())
                .await
                .unwrap_or(Err(TaskStoreError::Unavailable));
            match result {
                Ok(value) => return Ok(value),
                Err(error) => {
                    self.shared
                        .metrics
                        .record_storage_error(StorageOperation::Graph);
                    if !matches!(
                        error,
                        TaskStoreError::Unavailable | TaskStoreError::CommitUnknown(_)
                    ) {
                        return Err(self.fail(error));
                    }
                }
            }
            tokio::time::sleep(self.shared.settings.storage_retry_backoff()).await;
        }
    }
}
