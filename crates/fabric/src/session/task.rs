use super::{CloseReason, PeerSession, SessionTask};
use std::sync::atomic::Ordering;
use std::sync::Arc;
use tokio::task::JoinHandle;

impl PeerSession {
    pub(crate) fn task_count(&self) -> usize {
        self.tasks.lock().len()
    }

    pub(super) fn register_task(
        self: &Arc<Self>,
        name: &'static str,
        task: JoinHandle<()>,
        abort_on_close: bool,
    ) {
        let id = self.next_task.fetch_add(1, Ordering::Relaxed);
        let abort = task.abort_handle();
        let peer = self.peer;
        let weak_session = Arc::downgrade(self);
        let (registered, wait_for_registration) = tokio::sync::oneshot::channel();
        let monitor = tokio::spawn(async move {
            if wait_for_registration.await.is_err() {
                return;
            }
            let result = task.await;
            if let Some(session) = weak_session.upgrade() {
                let failure = match result {
                    Err(error) if !error.is_cancelled() => Some(format!(
                        "Fabric session {name} task {id} panicked for peer {peer}"
                    )),
                    Ok(()) if !session.is_closed() => Some(format!(
                        "Fabric session {name} task {id} exited before close for peer {peer}"
                    )),
                    _ => None,
                };
                if let Some(failure) = failure {
                    tracing::error!(%peer, task_id = id, task = name, "fabric session task failed");
                    session.close(CloseReason::Internal);
                    (session.failure_hook)(failure);
                }
                session.tasks.lock().remove(&id);
            }
        });
        let owned = SessionTask {
            abort,
            monitor: Some(monitor),
            abort_on_close,
        };
        let mut tasks = self.tasks.lock();
        if self.aborted.load(Ordering::Acquire) || (abort_on_close && self.is_closed()) {
            drop(tasks);
            drop(owned);
            return;
        }
        tasks.insert(id, owned);
        drop(tasks);
        let _ = registered.send(());
    }
}
