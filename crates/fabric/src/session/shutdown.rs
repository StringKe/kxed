use super::*;

impl Session {
    pub fn abort(&self) {
        self.aborted.store(true, Ordering::Release);
        self.close_queues();
        drop(std::mem::take(&mut *self.tasks.lock()));
    }

    pub async fn shutdown(&self) {
        self.shutdown_until(None).await;
    }

    pub(crate) async fn shutdown_by(&self, deadline: Instant) -> bool {
        self.shutdown_until(Some(deadline)).await
    }

    async fn shutdown_until(&self, deadline: Option<Instant>) -> bool {
        self.close();
        let mut guard = SessionShutdownGuard {
            session: self,
            armed: true,
        };
        let mut forced = false;
        loop {
            let tasks = std::mem::take(&mut *self.tasks.lock());
            if tasks.is_empty() {
                break;
            }
            forced |= drain_session_tasks(self, tasks, deadline, forced).await;
        }
        guard.armed = false;
        !forced
    }
}

async fn drain_session_tasks(
    session: &Session,
    tasks: HashMap<u64, SessionTask>,
    deadline: Option<Instant>,
    force_now: bool,
) -> bool {
    let aborts = tasks
        .values()
        .map(|task| task.abort.clone())
        .collect::<Vec<_>>();
    let mut pending = tasks
        .into_values()
        .map(SessionTask::shutdown)
        .collect::<FuturesUnordered<_>>();
    if force_now {
        force_session_tasks(session, &aborts, &mut pending).await;
        return true;
    }
    let Some(deadline) = deadline else {
        while pending.next().await.is_some() {}
        return false;
    };
    let timeout = tokio::time::sleep_until(deadline.into());
    tokio::pin!(timeout);
    loop {
        tokio::select! {
            biased;
            _ = &mut timeout => {
                force_session_tasks(session, &aborts, &mut pending).await;
                return true;
            }
            result = pending.next() => if result.is_none() {
                return false;
            }
        }
    }
}

async fn force_session_tasks(
    session: &Session,
    aborts: &[AbortHandle],
    pending: &mut FuturesUnordered<impl Future<Output = ()>>,
) {
    session.aborted.store(true, Ordering::Release);
    for abort in aborts {
        abort.abort();
    }
    while pending.next().await.is_some() {}
    let late = std::mem::take(&mut *session.tasks.lock());
    let mut late = late
        .into_values()
        .map(SessionTask::force_shutdown)
        .collect::<FuturesUnordered<_>>();
    while late.next().await.is_some() {}
}
