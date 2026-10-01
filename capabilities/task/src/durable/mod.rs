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
mod failure;
mod finish;
pub(crate) mod graph;
mod held;
mod job;
mod lease;
pub(crate) mod linked;
mod metered;
pub(crate) mod remote;
mod results;
mod signals;
pub(crate) use lease::{ExecutionLease, Renewal};

pub(crate) struct DurableRuntime {
    pub store: Arc<dyn TaskStore>,
    pub signals: Arc<signals::Signals>,
    pub results: results::ResultPoll,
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
        let store: Arc<dyn TaskStore> =
            Arc::new(metered::MeteredStore::new(store, shared.metrics.clone()));
        let stop = CancellationToken::new();
        let (signals, notifications) = signals::Signals::new();
        let signals = Arc::new(signals);
        let results = results::ResultPoll::new(
            signals.clone(),
            store.clone(),
            shared.settings.storage_poll_interval,
            shared.settings.control_deadline,
        );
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
        let handle = tokio::spawn(kxed_core::audit::as_actor(
            kxed_core::audit::Actor::scheduler(),
            async move {
                let result = tokio::try_join!(dispatcher, cancellations, forwarding).map(|_| ());
                // 直接 assembly 没有 supervisor，这条日志是 dispatcher 永久停止的唯一现场。
                if let Err(error) = &result {
                    tracing::error!(%error, "durable Task dispatcher stopped on a non-transient storage error; Task admission is closed");
                }
                result
            },
        ));
        Self {
            store,
            signals,
            results,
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

    /// 退出原因写进 supervisor 的 health failure，存储错误、panic 与无错误退出的处置不同，不能折叠成同一个 Unavailable。
    pub async fn failure(&self) -> String {
        let handle = self
            .handle
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .take();
        let Some(handle) = handle else {
            return "was already joined".to_owned();
        };
        match handle.await {
            Ok(Err(error)) => format!("stopped on a non-transient storage error: {error}"),
            Ok(Ok(())) => "exited without an error".to_owned(),
            Err(error) if error.is_panic() => "panicked".to_owned(),
            Err(_) => "was cancelled".to_owned(),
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
