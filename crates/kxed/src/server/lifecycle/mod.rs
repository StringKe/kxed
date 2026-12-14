mod drain;
mod drop;

use super::http_connections::HttpConnectionDrain;
use super::types::{Runtime, ShutdownTaskSet, TrackedChildTask};
use crate::plugin::PluginReadiness;
use drain::{drain_child_tasks, drain_runtime_tasks, drain_udp_receivers};
use std::collections::HashMap;
use std::sync::atomic::Ordering;
#[cfg(test)]
use std::sync::Arc;
use std::time::{Duration, Instant};

/// 在途请求交回 permit 是事件驱动的，但 Semaphore 没有「回到满额」的通知；
/// 轮询间隔取得足够小，停机路径上多花的墙钟可以忽略。
const SETTLE_POLL_INTERVAL: Duration = Duration::from_millis(5);

impl Runtime {
    /// 只停止接纳：ready 翻假挡住新连接与 WebSocket upgrade，关闭 http_request_slots 让新 HTTP 请求拿不到 permit 并收到明确的 503；已建连接不受影响，仍然可写。
    pub(crate) fn stop_admission(&self) {
        self.ready.store(false, Ordering::Release);
        self.http_request_slots.close();
    }

    /// 摘流段：只让 readyz 报 draining、退出新 dispatch 候选，业务准入照常，等负载均衡把本机摘出轮转后再进入 `begin_shutdown`。
    pub(crate) fn begin_retiring(&self) {
        self.retiring.store(true, Ordering::Release);
    }

    pub(crate) fn is_retiring(&self) -> bool {
        self.retiring.load(Ordering::Acquire)
    }

    /// 已建连接的收口信号：graceful HTTP server、TCP accept 循环、TCP 连接任务与 UDP receive 循环都订阅它，触发后连接读侧终止；停止接纳不能用它。
    pub(crate) fn begin_shutdown(&self) {
        self.stop_admission();
        // watch::Sender::send 在没有活跃 receiver 时不会写入新值，停机信号必须用 send_replace 落到状态上，否则 transport 已全部退出的进程会把优雅停机误判成异常退出。
        self.shutdown_tx.send_replace(true);
    }

    /// 在排空在途请求之前先等待全部 HTTP accept 循环退出并 drop TcpListener，确保不再接受任何新连接。
    pub(crate) async fn stop_http_accept_loops(&self, deadline: Instant) {
        let http_tasks: Vec<_> = {
            let mut guard = self.tasks.lock();
            let mut kept = Vec::with_capacity(guard.len());
            let mut http = Vec::new();
            for task in guard.drain(..) {
                if task.is_http() {
                    http.push(task);
                } else {
                    kept.push(task);
                }
            }
            *guard = kept;
            http
        };
        if http_tasks.is_empty() {
            return;
        }
        let aborts: Vec<_> = http_tasks
            .iter()
            .map(super::types::RuntimeTask::abort_handle)
            .collect();
        let mut pending: futures_util::stream::FuturesUnordered<_> = http_tasks
            .into_iter()
            .map(super::types::RuntimeTask::join)
            .collect();
        let timeout = tokio::time::sleep_until(deadline.into());
        tokio::pin!(timeout);
        loop {
            tokio::select! {
                biased;
                _ = &mut timeout => {
                    for task in &aborts {
                        task.abort();
                    }
                    while let Some(Some(error)) = futures_util::StreamExt::next(&mut pending).await {
                        self.task_failed(error);
                    }
                    self.task_failed("HTTP accept loop drain exceeded the shutdown deadline".into());
                    return;
                }
                result = futures_util::StreamExt::next(&mut pending) => match result {
                    Some(Some(error)) => self.task_failed(error),
                    Some(None) => {}
                    None => return,
                }
            }
        }
    }

    /// 停止接纳之后等在途 HTTP 请求把 permit 交回来，让随后的实体 deactivate 不必和还在写响应的 handler 抢同一条连接；到期就直接返回，不阻塞停机。
    pub(crate) async fn settle_http_requests(&self, deadline: Instant) {
        while self.http_request_slots.available_permits() < self.limits.http_max_in_flight {
            if Instant::now() >= deadline {
                return;
            }
            tokio::time::sleep(SETTLE_POLL_INTERVAL).await;
        }
    }

    /// `begin_shutdown` 后 WebSocket 与业务 TCP 停止交付新入站消息，等待已注册连接在 `deadline` 前自行结束；
    /// 超出 `deadline` 仍存活的连接由 `close_connections` 以 1012 截断。
    pub(crate) async fn settle_connections(&self, deadline: Instant) {
        while self.connection_counts.count() > 0 && Instant::now() < deadline {
            tokio::time::sleep(SETTLE_POLL_INTERVAL).await;
        }
    }

    /// 摘流、plugin drain 或 transport 收尾中的任一段；启动未就绪不算，停机计数据此只记停机造成的损失。
    pub(crate) fn is_stopping(&self) -> bool {
        self.is_retiring()
            || self.shutdown_requested()
            || self
                .plugin_readiness
                .as_ref()
                .is_some_and(PluginReadiness::is_draining)
    }

    /// transport supervisor 用它区分「优雅停机」与「任务异常退出」：graceful HTTP server 由这个信号收口，而 plugin stop token 要等 drain 的第一轮 request_stop 才置位，中间存在窗口。
    pub(crate) fn shutdown_requested(&self) -> bool {
        *self.shutdown_tx.borrow()
    }

    /// 长期 degraded 的放置面意味着本机对 Resident 与 Cron 只会返回 Unavailable，此时不能再向 LB 声明可接流量。
    pub(crate) fn placement_is_ready(&self) -> bool {
        self.placement_readiness.is_ready(&self.fabric)
    }

    pub(crate) fn takeover_is_ready(&self) -> bool {
        let settled = super::placement::takeover_settled(&self.plugin_state);
        self.placement_readiness
            .takeover_ready(&self.fabric, settled)
    }

    /// drain 窗口内 plugin admission 仍为真（本机还要作为放置与执行成员把已接纳工作跑完），外部新连接与新请求由 is_draining 单独挡住。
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
    pub(crate) async fn shutdown(self: &Arc<Self>) -> std::result::Result<(), String> {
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
        self.stop_tasks(deadline, deadline, deadline).await;

        let errors = std::mem::take(&mut *self.task_errors.lock());
        if errors.is_empty() {
            Ok(())
        } else {
            Err(errors.join("; "))
        }
    }

    /// `http_window` 约束已建 HTTP 连接的 graceful 等待，`udp_window` 约束已接纳 UDP handler，其余步骤共用全局 `deadline`。
    pub(crate) async fn stop_tasks(
        &self,
        http_window: Instant,
        udp_window: Instant,
        deadline: Instant,
    ) {
        let mut tasks = ShutdownTaskSet::collect(self);
        let runtime_tasks = tasks.take_runtime_tasks();
        let mut expired = drain_runtime_tasks(self, runtime_tasks, &tasks, Some(deadline)).await;
        if expired {
            self.task_failed("runtime task drain exceeded the shutdown deadline".into());
        }
        let udp_receivers = tasks.take_udp_receivers();
        if drain_udp_receivers(self, udp_receivers, udp_window.min(deadline)).await {
            tracing::warn!(
                target: "kxed::transport",
                "UDP handler drain slice elapsed; cancelled in-flight datagram handlers"
            );
        }

        // accept 循环已经退出，关 tracker 不会再有新连接落进来；先给已接纳的响应写完的机会，HTTP 窗口到了再取消，停机返回前 socket 与 permit 一定已经归还。
        // 全局 deadline 用完时后面几段拿不到预算：与取消同一时刻 abort 未 drain 的任务，否则它们的无 deadline join 会把停机无界挂住。
        let http = self
            .drain_http_connections(http_window, deadline, || tasks.abort_pending())
            .await;
        match http {
            HttpConnectionDrain::Settled => {}
            HttpConnectionDrain::Cancelled {
                connections,
                after_response,
            } => {
                tracing::warn!(
                    target: "kxed::transport",
                    connections,
                    after_response,
                    "{}",
                    http_drain_cancelled(connections, after_response)
                );
            }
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
        self.release_upgraded_lingers().await;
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

fn http_drain_cancelled(connections: usize, after_response: usize) -> String {
    let mut cancelled = Vec::new();
    if connections > 0 {
        cancelled.push(format!("{connections} open connection(s)"));
    }
    if after_response > 0 {
        cancelled.push(format!("{after_response} after_response task(s)"));
    }
    format!(
        "HTTP connection drain slice elapsed; cancelled {}",
        cancelled.join(" and ")
    )
}
