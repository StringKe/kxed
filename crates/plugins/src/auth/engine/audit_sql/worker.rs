use super::storage::{prepare_change, prepare_decision, write_batch_to_store, PreparedLine};
use super::{AuditSinkInner, SqlAuthzAuditSink};
use crate::auth::engine::audit::AuthzAuditSink;
use crate::seaorm::audit::history::AuditLogStore;
use kxed_core::audit::{
    AuthzChangeEvent, AuthzDecisionEvent, AUDIT_KIND_AUTHZ_CHANGE, AUDIT_KIND_AUTHZ_DECISION,
};
use kxed_core::auth::AuthzError;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::Duration;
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

async fn flush_batch(store: &dyn AuditLogStore, pending: &mut Vec<PreparedLine>) {
    if pending.is_empty() {
        return;
    }
    if let Err(err) = write_batch_to_store(store, pending).await {
        tracing::error!(
            target: "kxed::audit::sql",
            count = pending.len(),
            error = %err,
            "failed to persist authz audit batch"
        );
    }
    pending.clear();
}

fn push_event(pending: &mut Vec<PreparedLine>, cmd: AuditCommand) -> Option<oneshot::Sender<()>> {
    match cmd {
        AuditCommand::Decision(event) => match prepare_decision(&event) {
            Ok(prepared) => pending.push(prepared),
            Err(err) => tracing::error!(
                target: "kxed::audit::sql",
                error = %err,
                "failed to prepare authz_decision event"
            ),
        },
        AuditCommand::Change(event) => match prepare_change(&event) {
            Ok(prepared) => pending.push(prepared),
            Err(err) => tracing::error!(
                target: "kxed::audit::sql",
                error = %err,
                "failed to prepare authz_change event"
            ),
        },
        AuditCommand::Flush(done) => return Some(done),
    }
    None
}

async fn run_worker(
    mut rx: mpsc::Receiver<AuditCommand>,
    store: Arc<dyn AuditLogStore>,
    batch_size: usize,
    flush_interval: Duration,
) {
    let mut pending: Vec<PreparedLine> = Vec::with_capacity(batch_size);
    loop {
        if pending.is_empty() {
            let Some(cmd) = rx.recv().await else {
                break;
            };
            if let Some(done) = push_event(&mut pending, cmd) {
                let _ = done.send(());
                continue;
            }
            if pending.len() >= batch_size {
                flush_batch(&*store, &mut pending).await;
            }
            continue;
        }

        let sleep = tokio::time::sleep(flush_interval);
        tokio::pin!(sleep);
        loop {
            tokio::select! {
                cmd = rx.recv() => {
                    match cmd {
                        Some(cmd) => {
                            if let Some(done) = push_event(&mut pending, cmd) {
                                flush_batch(&*store, &mut pending).await;
                                let _ = done.send(());
                                break;
                            }
                            if pending.len() >= batch_size {
                                flush_batch(&*store, &mut pending).await;
                                break;
                            }
                        }
                        None => {
                            flush_batch(&*store, &mut pending).await;
                            return;
                        }
                    }
                }
                () = &mut sleep => {
                    flush_batch(&*store, &mut pending).await;
                    break;
                }
            }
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
        let (tx, rx) = mpsc::channel::<AuditCommand>(self.inner.capacity);
        let store = self.inner.store.clone();
        let batch_size = self.inner.batch_size.max(1);
        let flush_interval = self.inner.flush_interval;
        let handle = runtime.spawn(run_worker(rx, store, batch_size, flush_interval));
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

    /// 等待当前已入队的全部审计写入完成批量提交（供测试与优雅停机使用）。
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
