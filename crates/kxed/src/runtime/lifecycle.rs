use super::types::{
    Runtime, RuntimeTask, ShutdownTaskSet, TrackedChildTask, ACTIVE_RUNTIME, ACTIVE_RUNTIME_CACHE,
    ACTIVE_RUNTIME_GENERATION,
};
use crate::plugin::PluginReadiness;
#[cfg(test)]
use crate::AppErr;
use crate::Reject;
use futures_util::stream::FuturesUnordered;
use futures_util::StreamExt;
use std::collections::HashMap;
use std::future::Future;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Weak};
#[cfg(test)]
use std::time::Duration;
use std::time::Instant;
use tokio::task::JoinHandle;

impl Runtime {
    pub(crate) fn current() -> std::result::Result<Arc<Self>, Reject> {
        let runtime = active_runtime_weak().upgrade().ok_or(Reject::Closed)?;
        if runtime.is_operational() {
            Ok(runtime)
        } else {
            Err(Reject::Closed)
        }
    }

    pub(crate) fn begin_shutdown(&self) {
        self.ready.store(false, Ordering::Release);
        self.http_request_slots.close();
        let _ = self.shutdown_tx.send(true);
    }

    pub(crate) fn is_ready(&self) -> bool {
        self.is_accepting()
            && self.placement_is_ready()
            && self.task_errors.lock().is_empty()
            && self.tasks.lock().iter().all(|task| !task.is_finished())
    }

    /// 长期 degraded 的放置面意味着本机对 Resident 与 Cron 只会返回 Unavailable，此时不能再向 LB 声明可接流量。
    pub(crate) fn placement_is_ready(&self) -> bool {
        self.placement_readiness.is_ready(&self.fabric)
    }

    pub(crate) fn is_accepting(&self) -> bool {
        self.ready.load(Ordering::Acquire)
            && self
                .plugin_readiness
                .as_ref()
                .is_none_or(PluginReadiness::is_ready)
            && self.fabric.is_accepting()
    }

    pub(crate) fn is_operational(&self) -> bool {
        self.operational.load(Ordering::Acquire) && self.fabric.is_running()
    }

    pub(crate) fn end_operations(&self) {
        self.operational.store(false, Ordering::Release);
    }

    #[cfg(test)]
    pub(crate) async fn shutdown(self: &Arc<Self>) -> std::result::Result<(), AppErr> {
        self.begin_shutdown();
        if self.shutdown_started.swap(true, Ordering::AcqRel) {
            return Ok(());
        }

        self.close_connections();
        self.clear_udp_bindings();
        if let Err(error) = self.presence.shutdown().await {
            self.task_failed(format!("Presence shutdown: {error}"));
        }
        self.fabric.shutdown().await;
        for error in self.fabric.task_failures() {
            self.task_failed(format!("Fabric task: {error}"));
        }

        self.stop_tasks(Instant::now() + Duration::from_secs(12))
            .await;

        clear_active_runtime(self);

        let errors = std::mem::take(&mut *self.task_errors.lock());
        if errors.is_empty() {
            Ok(())
        } else {
            Err(AppErr::message(errors.join("; ")))
        }
    }

    pub(crate) async fn stop_tasks(&self, deadline: Instant) {
        let mut tasks = ShutdownTaskSet::collect(self);
        let runtime_tasks = tasks.take_runtime_tasks();
        let mut expired = drain_runtime_tasks(self, runtime_tasks, &tasks, Some(deadline)).await;
        if expired {
            self.task_failed("runtime task drain exceeded the shutdown deadline".into());
        }

        self.clear_udp_bindings();
        let udp_writers = tasks.take_udp_writers();
        let udp_expired =
            drain_runtime_tasks(self, udp_writers, &tasks, (!expired).then_some(deadline)).await;
        if udp_expired {
            self.task_failed("UDP writer drain exceeded the shutdown deadline".into());
        }
        expired |= udp_expired;

        let child_tasks = tasks.take_child_tasks();
        if drain_child_tasks(self, child_tasks, &tasks, (!expired).then_some(deadline)).await {
            self.task_failed("child task drain exceeded the shutdown deadline".into());
        }
        self.http_operations_slots.close();
    }

    pub(super) fn close_child_tasks(&self) -> HashMap<u64, TrackedChildTask> {
        let mut registry = self.child_tasks.lock();
        registry.open = false;
        std::mem::take(&mut registry.tasks)
    }

    pub(crate) fn emergency_stop(&self) {
        self.begin_shutdown();
        self.end_operations();
        self.close_connections();
        self.clear_udp_bindings();
        drop(std::mem::take(&mut *self.tasks.lock()));
        self.http_operations_slots.close();
        drop(self.close_child_tasks());
    }
}

pub(crate) fn active_runtime_weak() -> Weak<Runtime> {
    let generation = ACTIVE_RUNTIME_GENERATION.load(Ordering::Acquire);
    ACTIVE_RUNTIME_CACHE.with(|cache| {
        let mut cache = cache.borrow_mut();
        if cache.0 != generation {
            cache.0 = generation;
            cache.1 = ACTIVE_RUNTIME.read().clone();
        }
        cache.1.clone()
    })
}

pub(crate) fn install_active_runtime(runtime: &Arc<Runtime>) {
    *ACTIVE_RUNTIME.write() = Arc::downgrade(runtime);
    ACTIVE_RUNTIME_GENERATION.fetch_add(1, Ordering::Release);
}

pub(super) fn clear_active_runtime(runtime: &Arc<Runtime>) {
    let mut active = ACTIVE_RUNTIME.write();
    if active
        .upgrade()
        .is_some_and(|current| Arc::ptr_eq(&current, runtime))
    {
        *active = Weak::new();
        ACTIVE_RUNTIME_GENERATION.fetch_add(1, Ordering::Release);
    }
}

async fn drain_runtime_tasks(
    runtime: &Runtime,
    tasks: Vec<RuntimeTask>,
    owner: &ShutdownTaskSet<'_>,
    deadline: Option<Instant>,
) -> bool {
    let aborts = tasks
        .iter()
        .map(RuntimeTask::abort_handle)
        .collect::<Vec<_>>();
    let mut pending = tasks
        .into_iter()
        .map(RuntimeTask::join)
        .collect::<FuturesUnordered<_>>();
    let Some(deadline) = deadline else {
        record_runtime_results(runtime, &mut pending).await;
        return false;
    };
    let timeout = tokio::time::sleep_until(deadline.into());
    tokio::pin!(timeout);
    loop {
        tokio::select! {
            biased;
            _ = &mut timeout => {
                for task in &aborts {
                    task.abort();
                }
                owner.abort_pending();
                record_runtime_results(runtime, &mut pending).await;
                return true;
            }
            result = pending.next() => match result {
                Some(error) => record_runtime_result(runtime, error),
                None => return false,
            }
        }
    }
}

async fn record_runtime_results(
    runtime: &Runtime,
    pending: &mut FuturesUnordered<impl Future<Output = Option<String>>>,
) {
    while let Some(error) = pending.next().await {
        record_runtime_result(runtime, error);
    }
}

fn record_runtime_result(runtime: &Runtime, error: Option<String>) {
    if let Some(error) = error {
        runtime.task_failed(error);
    }
}

async fn drain_child_tasks(
    runtime: &Runtime,
    tasks: Vec<TrackedChildTask>,
    owner: &ShutdownTaskSet<'_>,
    deadline: Option<Instant>,
) -> bool {
    let aborts = tasks
        .iter()
        .filter_map(|task| task.task.as_ref().map(JoinHandle::abort_handle))
        .collect::<Vec<_>>();
    let mut pending = tasks
        .into_iter()
        .map(TrackedChildTask::join)
        .collect::<FuturesUnordered<_>>();
    let Some(deadline) = deadline else {
        record_child_results(runtime, &mut pending).await;
        return false;
    };
    let timeout = tokio::time::sleep_until(deadline.into());
    tokio::pin!(timeout);
    loop {
        tokio::select! {
            biased;
            _ = &mut timeout => {
                for task in &aborts {
                    task.abort();
                }
                owner.abort_pending();
                record_child_results(runtime, &mut pending).await;
                return true;
            }
            result = pending.next() => match result {
                Some(result) => record_child_result(runtime, result),
                None => return false,
            }
        }
    }
}

async fn record_child_results(
    runtime: &Runtime,
    pending: &mut FuturesUnordered<
        impl Future<Output = std::result::Result<(), tokio::task::JoinError>>,
    >,
) {
    while let Some(result) = pending.next().await {
        record_child_result(runtime, result);
    }
}

fn record_child_result(runtime: &Runtime, result: std::result::Result<(), tokio::task::JoinError>) {
    match result {
        Ok(()) => {}
        Err(error) if error.is_cancelled() => {}
        Err(error) => runtime.task_failed(format!("child task: {error}")),
    }
}
