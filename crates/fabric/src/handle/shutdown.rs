use super::*;

impl FabricHandle {
    pub async fn shutdown(&self) {
        self.shutdown_until(Some(Instant::now())).await;
    }

    pub async fn shutdown_by(&self, deadline: Instant) -> bool {
        self.shutdown_until(Some(deadline)).await
    }

    async fn shutdown_until(&self, deadline: Option<Instant>) -> bool {
        let _shutdown_lock = self.inner.shutdown_lock.lock().await;
        if self.inner.shutdown_done.load(Ordering::Acquire) {
            return true;
        }
        let mut guard = FabricShutdownGuard {
            inner: &self.inner,
            armed: true,
        };
        self.begin_shutdown();
        self.inner.membership_epoch_tx.lock().take();

        let mut graceful = wait_fabric_inbound(&self.inner, deadline).await;
        self.inner.ask_handlers.close();
        self.inner.close_notify.notify_waiters();
        close_fabric_sessions(&self.inner);
        drain_tasks(&self.inner).await;
        graceful &= deadline.is_none_or(|deadline| Instant::now() < deadline);

        let sessions = take_fabric_sessions(&self.inner);
        graceful &= shutdown_fabric_sessions(&sessions, deadline).await;
        self.inner.metrics.sessions.store(0, Ordering::Relaxed);
        self.inner.asks.fail_all(AskErr::Interrupted);
        self.inner.acks.fail_all(AckErr::Interrupted);

        let membership = self.inner.membership.lock().take();
        if let Some(membership) = membership {
            let (result, stopped_gracefully) = match deadline {
                Some(deadline) => membership.shutdown_by(deadline).await,
                None => (membership.shutdown().await, true),
            };
            graceful &= stopped_gracefully;
            if let Err(error) = result {
                tracing::warn!(error = %error, "fabric membership shutdown failed");
            }
        }
        self.inner.shutdown_done.store(true, Ordering::Release);
        guard.armed = false;
        graceful
    }

    pub fn emergency_stop(&self) {
        emergency_stop_inner(&self.inner);
    }

    pub fn begin_shutdown(&self) {
        self.inner.inbound.close();
        self.inner.closed.store(true, Ordering::Release);
        for session in self.inner.sessions.lock().values() {
            session.close_outbound();
            session.pause_app(false);
        }
        for session in self.inner.retired_sessions.lock().iter() {
            session.close_outbound();
            session.pause_app(false);
        }
    }
}

async fn wait_fabric_inbound(inner: &Inner, deadline: Option<Instant>) -> bool {
    match deadline {
        Some(deadline) => tokio::time::timeout_at(deadline.into(), inner.inbound.wait_idle())
            .await
            .is_ok(),
        None => {
            inner.inbound.wait_idle().await;
            true
        }
    }
}

fn close_fabric_sessions(inner: &Inner) {
    for session in inner.sessions.lock().values() {
        session.close();
    }
    for session in inner.retired_sessions.lock().iter() {
        session.close();
    }
}

fn take_fabric_sessions(inner: &Inner) -> OwnedSessions {
    let mut sessions = inner
        .sessions
        .lock()
        .drain()
        .map(|(_, session)| session)
        .collect::<Vec<_>>();
    sessions.extend(std::mem::take(&mut *inner.retired_sessions.lock()));
    OwnedSessions { sessions }
}

async fn shutdown_fabric_sessions(sessions: &OwnedSessions, deadline: Option<Instant>) -> bool {
    let mut pending = sessions
        .sessions
        .iter()
        .map(|session| async move {
            match deadline {
                Some(deadline) => session.shutdown_by(deadline).await,
                None => {
                    session.shutdown().await;
                    true
                }
            }
        })
        .collect::<FuturesUnordered<_>>();
    let mut graceful = true;
    while let Some(stopped_gracefully) = pending.next().await {
        graceful &= stopped_gracefully;
    }
    graceful
}
