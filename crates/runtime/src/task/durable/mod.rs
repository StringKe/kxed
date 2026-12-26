use crate::task::registry::Registry;
use crate::task::runtime::RuntimeShared;
use crate::task::storage::{TaskStore, TaskStoreError};
use std::future::Future;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::task::JoinHandle;
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;
use tokio_util::task::TaskTracker;

mod claim;
pub(crate) mod clock;
pub(crate) mod cron;
#[cfg(feature = "testing")]
mod cron_shift;
mod dispatch;
pub(crate) mod envelope;
mod failure;
mod finish;
pub(crate) mod followers;
pub(crate) mod graph;
mod held;
mod job;
mod lease;
pub(crate) mod linked;
mod metered;
pub(crate) mod remote;
mod results;
mod signals;
pub(crate) use finish::{SettledTask, report_settled};
pub(crate) use lease::{ExecutionLease, ProgressRefused, Renewal};

pub(crate) struct DurableRuntime {
    pub store: Arc<dyn TaskStore>,
    #[cfg(feature = "testing")]
    cron_shift: Arc<cron_shift::CronShift>,
    pub signals: Arc<signals::Signals>,
    pub results: results::ResultPoll,
    pub linked: linked::LinkedCancellation,
    stop: CancellationToken,
    handle: Mutex<Option<JoinHandle<Result<(), TaskStoreError>>>>,
    /// dispatcher 已因非暂时错误退出；关联取消仍在收尾时 handle 尚未结束，准入要立即按关闭处理。
    failed: Arc<AtomicBool>,
    releases: TaskTracker,
    release_limit: Duration,
    control_timeout: Duration,
}

impl DurableRuntime {
    pub fn start(
        store: Arc<dyn TaskStore>,
        shared: Arc<RuntimeShared>,
        registry: Arc<Registry>,
        control: Arc<dyn crate::task::TaskControlAdapter>,
    ) -> Self {
        if let Some(group) = store.group_commit_metrics() {
            shared.metrics.attach_group_commit(group);
        }
        let metered = Arc::new(metered::MeteredStore::new(store, shared.metrics.clone()));
        #[cfg(feature = "testing")]
        let cron_shift = metered.shift.clone();
        let store: Arc<dyn TaskStore> = metered;
        let stop = CancellationToken::new();
        tokio::spawn(clock::watch(
            store.clone(),
            shared.metrics.clone(),
            shared.settings.storage_lease_duration / 3,
            shared.settings.control_timeout(),
            stop.clone(),
        ));
        let (signals, notifications) = signals::Signals::new();
        let signals = Arc::new(signals);
        let results = results::ResultPoll::new(
            signals.clone(),
            store.clone(),
            shared.settings.storage_poll_interval(),
            shared.settings.control_timeout(),
        );
        let (linked, requests) = linked::LinkedCancellation::new(&shared.settings, stop.clone());
        let failed = Arc::new(AtomicBool::new(false));
        let releases = TaskTracker::new();
        let settings = &shared.settings;
        let control_timeout = settings.control_timeout();
        let release_limit = control_timeout + settings.storage_poll_interval();
        let linger = settings.control_timeout() + settings.storage_retry_backoff();
        let dispatcher = dispatch::run(
            store.clone(),
            shared.clone(),
            registry,
            stop.clone(),
            signals.clone(),
            releases.clone(),
        );
        let cancellations = linked::run(
            requests,
            store.clone(),
            shared,
            signals.clone(),
            stop.clone(),
        );
        let producers_done = CancellationToken::new();
        let forwarding = signals::forward(notifications, control, producers_done.clone());
        let halt = (stop.clone(), failed.clone());
        let handle = tokio::spawn(kxed_core::audit::within_actor(
            kxed_core::audit::Actor::scheduler(),
            async move {
                let producers = async {
                    let result = join(dispatcher, cancellations, halt, linger).await;
                    producers_done.cancel();
                    result
                };
                let (result, forwarded) = tokio::join!(producers, forwarding);
                let result = result.and(forwarded);
                // 直接 assembly 没有 supervisor，这条日志是 dispatcher 永久停止的唯一现场。
                if let Err(error) = &result {
                    tracing::error!(%error, "durable Task dispatcher stopped on a non-transient storage error; Task admission is closed");
                }
                result
            },
        ));
        Self {
            store,
            #[cfg(feature = "testing")]
            cron_shift,
            signals,
            results,
            linked,
            stop,
            handle: Mutex::new(Some(handle)),
            failed,
            releases,
            release_limit,
            control_timeout,
        }
    }

    pub fn is_finished(&self) -> bool {
        self.failed.load(Ordering::Acquire)
            || self
                .handle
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

    pub async fn shutdown_by(
        &self,
        deadline: Instant,
    ) -> Result<(), crate::task::TaskControlError> {
        self.stop.cancel();
        let handle = self
            .handle
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .take();
        let result = match handle {
            None => Ok(()),
            Some(mut handle) => match tokio::time::timeout_at(deadline, &mut handle).await {
                Ok(Ok(Ok(()))) => Ok(()),
                Ok(_) => Err(crate::task::TaskControlError::OwnerUnavailable),
                Err(_) => {
                    handle.abort();
                    let _ = handle.await;
                    Err(crate::task::TaskControlError::Timeout)
                }
            },
        };
        // abort 丢弃的 dispatcher 在后台交还租约，关闭存储前须等待交还完成（越过调用方期限不超过一个 control_timeout）。
        self.releases.close();
        let overrun = deadline
            .checked_add(self.control_timeout)
            .unwrap_or(deadline);
        let release_deadline = (Instant::now() + self.release_limit).min(overrun);
        let _ = tokio::time::timeout_at(release_deadline, self.releases.wait()).await;
        result
    }
}

/// dispatcher 因非暂时错误退出时，关联取消按停机收尾：排队的接纳答 `Closed`，已触发的取消在控制时限内落库。
async fn join(
    dispatcher: impl Future<Output = Result<(), TaskStoreError>>,
    others: impl Future<Output = Result<(), TaskStoreError>>,
    (stop, failed): (CancellationToken, Arc<AtomicBool>),
    linger: Duration,
) -> Result<(), TaskStoreError> {
    tokio::pin!(dispatcher, others);
    tokio::select! {
        result = &mut dispatcher => match result {
            Ok(()) => others.await,
            Err(error) => {
                failed.store(true, Ordering::Release);
                stop.cancel();
                let _ = tokio::time::timeout(linger, others).await;
                Err(error)
            }
        },
        result = &mut others => match result {
            Ok(()) => dispatcher.await,
            Err(error) => Err(error),
        },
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
