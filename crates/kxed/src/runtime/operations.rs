use super::admission::{ConnectionAdmission, ConnectionProtocol, ConnectionReject};
use super::types::{Runtime, TrackedChildTask};
use futures_util::FutureExt;
use std::future::Future;
use std::panic::AssertUnwindSafe;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Weak};

impl Runtime {
    /// 没有请求上下文的入口（TCP decoder、UDP datagram、dispatch）传 `None`。
    pub(crate) fn handler_panicked(
        &self,
        protocol: &'static str,
        handler: &'static str,
        request_id: Option<&str>,
    ) {
        self.handler_panic.fetch_add(1, Ordering::Relaxed);
        // payload 可能含业务数据，只记源码位置；原文已由 handler panic hook 拦在 stderr 之外。
        let location = kxed_core::take_handler_panic_location();
        crate::protocol::http::error_report::handler_panicked(
            protocol,
            location.as_deref(),
            request_id,
        );
        tracing::error!(
            category = "panic",
            status = "failed",
            handler,
            protocol,
            lifecycle = "terminated",
            location = location.as_deref(),
            request_id,
            "handler panicked"
        );
    }

    /// HTTP 请求与业务 TCP 连接共用一个序号源：同一进程内 request id 不重复。
    pub(crate) fn next_request_id(&self) -> Arc<str> {
        self.request_ids.next(self.presence.conns.alloc().0)
    }

    pub(crate) fn task_failed(&self, error: String) {
        self.ready.store(false, Ordering::SeqCst);
        tracing::error!(error = %error, "kxed runtime task failed");
        self.task_errors.lock().push(error);
    }

    pub(crate) fn close_connections(&self) {
        let connections = self
            .connections
            .lock()
            .values()
            .filter_map(Weak::upgrade)
            .collect::<Vec<_>>();
        for connection in connections {
            let _ = connection.close();
        }
    }

    pub(crate) fn connections_added(&self, added: u64) {
        if added == 0 {
            return;
        }
        self.connection_count_add(added);
        self.publish_connection_count();
    }

    pub(crate) fn connections_removed(&self, removed: u64) {
        if removed == 0 {
            return;
        }
        self.connection_count_sub(removed);
        self.publish_connection_count();
    }

    pub(crate) fn connection_count_add(&self, added: u64) {
        if added == 0 {
            return;
        }
        let _ = self
            .connection_count
            .fetch_update(Ordering::AcqRel, Ordering::Acquire, |count| {
                Some(count.saturating_add(added))
            });
    }

    pub(crate) fn connection_count_sub(&self, removed: u64) {
        if removed == 0 {
            return;
        }
        let _ = self
            .connection_count
            .fetch_update(Ordering::AcqRel, Ordering::Acquire, |count| {
                Some(count.saturating_sub(removed))
            });
    }

    pub(crate) fn publish_connection_count(&self) {
        if self
            .connection_count_publishing
            .swap(true, Ordering::AcqRel)
        {
            return;
        }
        loop {
            let count = self.connection_count.load(Ordering::Acquire);
            self.fabric.set_connection_count(count);
            self.connection_count_publishing
                .store(false, Ordering::Release);
            if self.connection_count.load(Ordering::Acquire) == count
                || self
                    .connection_count_publishing
                    .swap(true, Ordering::AcqRel)
            {
                return;
            }
        }
    }

    fn consume_completed_child_tasks(&self, reaped: usize) {
        if reaped > 0 {
            let _ = self.completed_child_tasks.fetch_update(
                Ordering::AcqRel,
                Ordering::Acquire,
                |completed| Some(completed.saturating_sub(reaped)),
            );
        }
    }

    #[cfg(test)]
    pub(crate) fn reap_finished_child_tasks(&self) -> usize {
        let reaped = self.child_tasks.lock().reap_finished();
        self.consume_completed_child_tasks(reaped);
        reaped
    }

    pub(super) fn reap_finished_child_tasks_if_hint(&self) -> usize {
        let mut tasks = self.child_tasks.lock();
        if self.completed_child_tasks.load(Ordering::Acquire) == 0 {
            return 0;
        }
        let reaped = tasks.reap_finished();
        drop(tasks);
        self.consume_completed_child_tasks(reaped);
        reaped
    }

    #[cfg(test)]
    pub(crate) fn child_tasks_are_empty(&self) -> bool {
        self.reap_finished_child_tasks();
        self.child_tasks.lock().tasks.is_empty()
    }

    /// 连接任务包在 `connection` span 里，handler 内的日志都带上 `request_id`。
    pub(crate) fn track_connection_task<F>(
        self: &Arc<Self>,
        future: F,
        kind: ConnectionProtocol,
        handler: &'static str,
        admission: ConnectionAdmission,
        request_id: Arc<str>,
    ) -> bool
    where
        F: Future<Output = ()> + Send + 'static,
    {
        use tracing::Instrument as _;
        let mut tasks = self.child_tasks.lock();
        if !tasks.open || !self.is_operational() {
            drop(tasks);
            self.connection_task_rejected(kind, ConnectionReject::Closed);
            return false;
        }
        let mut reaped = 0;
        if tasks.tasks.len() >= self.connection_capacity {
            reaped = tasks.reap_finished();
            if tasks.tasks.len() >= self.connection_capacity {
                drop(tasks);
                self.consume_completed_child_tasks(reaped);
                self.connection_task_rejected(kind, ConnectionReject::Busy);
                return false;
            }
        }
        let protocol = kind.label();
        let id = self.next_child_task.fetch_add(1, Ordering::Relaxed);
        let runtime = Arc::downgrade(self);
        let span = tracing::info_span!("connection.serve", protocol, request_id = &*request_id);
        let task = tokio::spawn(
            async move {
                let panicked = AssertUnwindSafe(future).catch_unwind().await.is_err();
                if let Some(runtime) = runtime.upgrade() {
                    if panicked {
                        runtime.handler_panicked(protocol, handler, Some(&request_id));
                    }
                    runtime
                        .completed_child_tasks
                        .fetch_add(1, Ordering::Release);
                }
                admission
            }
            .instrument(span),
        );
        tasks.tasks.insert(id, TrackedChildTask::new(task));
        drop(tasks);
        self.consume_completed_child_tasks(reaped);
        true
    }

    /// admission 已放行、handler 却没能启动时 socket 被直接丢弃，只有计数与日志能把它和正常收口区分开。
    fn connection_task_rejected(&self, kind: ConnectionProtocol, reject: ConnectionReject) {
        self.connection_admission_rejects.record(kind, reject);
        tracing::warn!(
            category = "admission",
            status = "rejected",
            protocol = kind.label(),
            lifecycle = "spawn",
            reason = ?reject,
            "admitted connection dropped before its handler started"
        );
    }

    #[cfg(test)]
    pub(crate) fn track_child_task<F>(
        self: &Arc<Self>,
        future: F,
        protocol: &'static str,
        handler: &'static str,
    ) -> bool
    where
        F: Future<Output = ()> + Send + 'static,
    {
        let kind = if protocol == "websocket" {
            ConnectionProtocol::WebSocket
        } else {
            ConnectionProtocol::Tcp
        };
        let Ok(admission) = self.try_admit_connection(kind, None) else {
            return false;
        };
        let request_id = self.next_request_id();
        self.track_connection_task(future, kind, handler, admission, request_id)
    }
}
