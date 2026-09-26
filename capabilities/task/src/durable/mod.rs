use crate::registry::Registry;
use crate::runtime::RuntimeShared;
use crate::storage::{TaskStore, TaskStoreError};
use std::sync::{Arc, Mutex};
use tokio::task::JoinHandle;
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;

mod claim;
pub(crate) mod cron;
mod dispatch;
pub(crate) mod envelope;
pub(crate) mod graph;
mod job;
mod lease;
pub(crate) mod linked;
pub(crate) mod remote;
mod signals;
pub(crate) use lease::{ExecutionLease, Renewal};

pub(crate) struct DurableRuntime {
    pub store: Arc<dyn TaskStore>,
    pub signals: Arc<signals::Signals>,
    pub linked: linked::LinkedCancellation,
    stop: CancellationToken,
    handle: Mutex<Option<JoinHandle<Result<(), TaskStoreError>>>>,
}

impl DurableRuntime {
    pub fn start(
        store: Arc<dyn TaskStore>,
        shared: Arc<RuntimeShared>,
        registry: Arc<Registry>,
        control: Arc<dyn crate::TaskControlAdapter>,
    ) -> Self {
        let stop = CancellationToken::new();
        let (signals, notifications) = signals::Signals::new();
        let signals = Arc::new(signals);
        let (linked, requests) = linked::LinkedCancellation::new(&shared.settings, stop.clone());
        let dispatcher = dispatch::run(
            store.clone(),
            shared.clone(),
            registry,
            stop.clone(),
            signals.clone(),
        );
        let cancellations = linked::run(
            requests,
            store.clone(),
            shared,
            signals.clone(),
            stop.clone(),
        );
        let forwarding = signals::forward(notifications, control, stop.clone());
        let handle = tokio::spawn(async move {
            tokio::try_join!(dispatcher, cancellations, forwarding).map(|_| ())
        });
        Self {
            store,
            signals,
            linked,
            stop,
            handle: Mutex::new(Some(handle)),
        }
    }

    pub fn is_finished(&self) -> bool {
        self.handle
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .as_ref()
            .is_none_or(JoinHandle::is_finished)
    }

    pub async fn failure(&self) -> TaskStoreError {
        let handle = self
            .handle
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .take();
        match handle {
            Some(handle) => match handle.await {
                Ok(Err(error)) => error,
                _ => TaskStoreError::Unavailable,
            },
            None => TaskStoreError::Unavailable,
        }
    }

    pub async fn shutdown(&self, deadline: Instant) -> Result<(), crate::TaskControlError> {
        self.stop.cancel();
        let handle = self
            .handle
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .take();
        let Some(mut handle) = handle else {
            return Ok(());
        };
        match tokio::time::timeout_at(deadline, &mut handle).await {
            Ok(Ok(Ok(()))) => Ok(()),
            Ok(_) => Err(crate::TaskControlError::OwnerUnavailable),
            Err(_) => {
                handle.abort();
                let _ = handle.await;
                Err(crate::TaskControlError::Timeout)
            }
        }
    }
}

impl Drop for DurableRuntime {
    fn drop(&mut self) {
        self.stop.cancel();
        if let Some(handle) = self
            .handle
            .get_mut()
            .unwrap_or_else(|error| error.into_inner())
            .take()
        {
            handle.abort();
        }
    }
}
