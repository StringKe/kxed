use super::storage::{write_change_to_store, write_decision_to_store};
use super::{AuditSinkInner, SqlAuthzAuditSink};
use crate::auth::engine::audit::AuthzAuditSink;
use kxed_core::audit::{
    AuthzChangeEvent, AuthzDecisionEvent, AUDIT_KIND_AUTHZ_CHANGE, AUDIT_KIND_AUTHZ_DECISION,
};
use kxed_core::auth::AuthzError;
use std::sync::atomic::Ordering;
use tokio::sync::{mpsc, oneshot};
use tokio::task::JoinHandle;

pub(super) enum AuditCommand {
    Decision(AuthzDecisionEvent),
    Change(AuthzChangeEvent),
    Flush(oneshot::Sender<()>),
}

pub(super) struct AuditWorker {
    pub(super) tx: mpsc::Sender<AuditCommand>,
    pub(super) handle: JoinHandle<()>,
}

impl Drop for AuditSinkInner {
    fn drop(&mut self) {
        if let Some(worker) = self.worker.get_mut().take() {
            // 关闭发送端，让后台 worker 将通道中已入队事件全部落库后自然退出，避免截断或孤儿泄漏。
            drop(worker.tx);
            drop(worker.handle);
        }
    }
}

impl SqlAuthzAuditSink {
    pub(super) fn ensure_worker(&self) -> Option<mpsc::Sender<AuditCommand>> {
        let mut guard = self.inner.worker.lock();
        if let Some(worker) = guard.as_ref() {
            if !worker.tx.is_closed() {
                return Some(worker.tx.clone());
            }
        }
        let runtime = tokio::runtime::Handle::try_current().ok()?;
        let (tx, mut rx) = mpsc::channel::<AuditCommand>(self.inner.capacity);
        let store = self.inner.store.clone();
        let handle = runtime.spawn(async move {
            while let Some(cmd) = rx.recv().await {
                match cmd {
                    AuditCommand::Decision(event) => {
                        if let Err(err) = write_decision_to_store(&*store, &event).await {
                            tracing::error!(
                                target: "kxed::audit::sql",
                                error = %err,
                                "failed to persist authz_decision event"
                            );
                        }
                    }
                    AuditCommand::Change(event) => {
                        if let Err(err) = write_change_to_store(&*store, &event).await {
                            tracing::error!(
                                target: "kxed::audit::sql",
                                error = %err,
                                "failed to persist authz_change event"
                            );
                        }
                    }
                    AuditCommand::Flush(done) => {
                        let _ = done.send(());
                    }
                }
            }
        });
        *guard = Some(AuditWorker {
            tx: tx.clone(),
            handle,
        });
        Some(tx)
    }

    fn enqueue(&self, cmd: AuditCommand, kind: &'static str) {
        let Some(tx) = self.ensure_worker() else {
            let dropped = self.inner.dropped_events.fetch_add(1, Ordering::Relaxed) + 1;
            tracing::error!(
                target: "kxed::audit::sql",
                kind,
                dropped,
                "SqlAuthzAuditSink called outside Tokio runtime; dropping audit event"
            );
            return;
        };
        match tx.try_send(cmd) {
            Ok(()) => {}
            Err(mpsc::error::TrySendError::Full(_)) => {
                let dropped = self.inner.dropped_events.fetch_add(1, Ordering::Relaxed) + 1;
                tracing::error!(
                    target: "kxed::audit::sql",
                    kind,
                    capacity = self.inner.capacity,
                    dropped,
                    "authz audit bounded queue is full; dropping event"
                );
            }
            Err(mpsc::error::TrySendError::Closed(_)) => {
                let dropped = self.inner.dropped_events.fetch_add(1, Ordering::Relaxed) + 1;
                tracing::error!(
                    target: "kxed::audit::sql",
                    kind,
                    dropped,
                    "authz audit worker channel closed; dropping event"
                );
            }
        }
    }

    /// 等待当前已入队的全部审计写入完成提交（供测试与优雅停机使用）。
    pub async fn flush(&self) -> Result<(), AuthzError> {
        let tx = {
            let guard = self.inner.worker.lock();
            guard.as_ref().map(|w| w.tx.clone())
        };
        let Some(tx) = tx else {
            return Ok(());
        };
        let (done_tx, done_rx) = oneshot::channel();
        if tx.send(AuditCommand::Flush(done_tx)).await.is_err() {
            return Err(AuthzError::Unavailable(
                "authz audit worker exited before flush".to_owned(),
            ));
        }
        done_rx.await.map_err(|_| {
            AuthzError::Unavailable("authz audit worker exited before flush".to_owned())
        })
    }

    /// 优雅停机：排空已入队审计事件、关闭通道并等待后台 worker 任务退出。
    pub async fn shutdown(&self) -> Result<(), AuthzError> {
        let worker = {
            let mut guard = self.inner.worker.lock();
            guard.take()
        };
        let Some(AuditWorker { tx, handle }) = worker else {
            return Ok(());
        };
        let (done_tx, done_rx) = oneshot::channel();
        let flush_res = if tx.send(AuditCommand::Flush(done_tx)).await.is_err() {
            Err(AuthzError::Unavailable(
                "authz audit worker exited before shutdown flush".to_owned(),
            ))
        } else {
            done_rx.await.map_err(|_| {
                AuthzError::Unavailable(
                    "authz audit worker exited before shutdown flush".to_owned(),
                )
            })
        };
        drop(tx);
        if let Err(err) = handle.await {
            tracing::error!(
                target: "kxed::audit::sql",
                error = %err,
                "authz audit worker task failed during shutdown"
            );
        }
        flush_res
    }
}

impl AuthzAuditSink for SqlAuthzAuditSink {
    fn record_decision(&self, event: AuthzDecisionEvent) {
        self.enqueue(AuditCommand::Decision(event), AUDIT_KIND_AUTHZ_DECISION);
    }

    fn record_change(&self, event: AuthzChangeEvent) {
        self.enqueue(AuditCommand::Change(event), AUDIT_KIND_AUTHZ_CHANGE);
    }
}
