mod drop;

use super::http_connections::HttpConnectionDrain;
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
use std::time::{Duration, Instant};
use tokio::task::JoinHandle;

/// 在途请求交回 permit 是事件驱动的，但 Semaphore 没有「回到满额」的通知；
/// 轮询间隔取得足够小，停机路径上多花的墙钟可以忽略。
const SETTLE_POLL_INTERVAL: Duration = Duration::from_millis(5);

impl Runtime {
    pub(crate) fn current() -> std::result::Result<Arc<Self>, Reject> {
        let runtime = active_runtime_weak().upgrade().ok_or(Reject::Closed)?;
        if runtime.is_operational() {
            Ok(runtime)
        } else {
            Err(Reject::Closed)
        }
    }

    /// 只停止接纳：ready 翻假挡住新连接与 WebSocket upgrade，关闭 http_request_slots
    /// 让新 HTTP 请求拿不到 permit 并收到明确的 503。已建连接不受影响，仍然可写。
    pub(crate) fn stop_admission(&self) {
        self.ready.store(false, Ordering::Release);
        self.http_request_slots.close();
    }

    /// 已建连接的收口信号：graceful HTTP server、TCP accept 循环、TCP 连接任务与
    /// UDP receive 循环都订阅它，触发后连接读侧终止。停止接纳不能用它。
    pub(crate) fn begin_shutdown(&self) {
        self.stop_admission();
        // watch::Sender::send 在没有活跃 receiver 时不会写入新值，停机信号必须用 send_replace 落到状态上，
        // 否则 transport 已全部退出的进程会把优雅停机误判成异常退出。
        self.shutdown_tx.send_replace(true);
    }

    /// 停止接纳之后等在途 HTTP 请求把 permit 交回来，让随后的实体 deactivate
    /// 不必和还在写响应的 handler 抢同一条连接。到期就直接返回，不阻塞停机。
    pub(crate) async fn settle_http_requests(&self, deadline: Instant) {
        while self.http_request_slots.available_permits() < self.http_max_in_flight {
            if Instant::now() >= deadline {
                return;
            }
            tokio::time::sleep(SETTLE_POLL_INTERVAL).await;
        }
    }

    /// transport supervisor 用它区分「优雅停机」与「任务异常退出」：graceful HTTP server 由这个
    /// 信号收口，而 plugin stop token 要等 drain 的第一轮 request_stop 才置位，中间存在窗口。
    pub(crate) fn shutdown_requested(&self) -> bool {
        *self.shutdown_tx.borrow()
    }

    pub(crate) fn is_ready(&self) -> bool {
        self.is_accepting()
            && self
                .plugin_readiness
                .as_ref()
                .is_none_or(PluginReadiness::plugins_ready)
            && self.placement_is_ready()
            && self.task_errors.lock().is_empty()
            && self.tasks.lock().iter().all(|task| !task.is_finished())
    }

    /// 长期 degraded 的放置面意味着本机对 Resident 与 Cron 只会返回 Unavailable，此时不能再向 LB 声明可接流量。
    pub(crate) fn placement_is_ready(&self) -> bool {
        self.placement_readiness.is_ready(&self.fabric)
    }

    /// drain 窗口内 plugin admission 仍为真（本机还要作为放置与执行成员把已接纳工作跑完），
    /// 外部新连接与新请求由 is_draining 单独挡住。
    pub(crate) fn is_accepting(&self) -> bool {
        self.ready.load(Ordering::Acquire)
            && self.plugin_readiness.as_ref().is_none_or(|readiness| {
                readiness.is_ready() && !PluginReadiness::is_draining(readiness)
            })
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

        let deadline = Instant::now() + Duration::from_secs(12);
        self.stop_tasks(deadline, deadline).await;

        clear_active_runtime(self);

        let errors = std::mem::take(&mut *self.task_errors.lock());
        if errors.is_empty() {
            Ok(())
        } else {
            Err(AppErr::message(errors.join("; ")))
        }
    }

    /// `http_window` 只约束已建 HTTP 连接的 graceful 等待，其余步骤共用全局 `deadline`。
    pub(crate) async fn stop_tasks(&self, http_window: Instant, deadline: Instant) {
        let mut tasks = ShutdownTaskSet::collect(self);
        let runtime_tasks = tasks.take_runtime_tasks();
        let mut expired = drain_runtime_tasks(self, runtime_tasks, &tasks, Some(deadline)).await;
        if expired {
            self.task_failed("runtime task drain exceeded the shutdown deadline".into());
        }

        // accept 循环已经退出，关 tracker 不会再有新连接落进来；先给已接纳的响应写完的机会，HTTP 窗口到了再取消，停机返回前 socket 与 permit 一定已经归还。
        // 全局 deadline 用完时后面几段拿不到预算：与取消同一时刻 abort 未 drain 的任务，否则它们的无 deadline join 会把停机无界挂住。
        let http = self
            .drain_http_connections(http_window, deadline, || tasks.abort_pending())
            .await;
        match http {
            HttpConnectionDrain::Settled => {}
            HttpConnectionDrain::Cancelled(connections) => self.task_failed(format!(
                "HTTP connection drain slice elapsed; cancelled {connections} open connection(s)"
            )),
            HttpConnectionDrain::Expired => {
                self.task_failed("HTTP connection drain exceeded the shutdown deadline".into());
                expired = true;
            }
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
        self.cancel_http_connections();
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
