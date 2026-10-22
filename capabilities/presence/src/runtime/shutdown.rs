use super::{FrameRetry, PresenceRuntime};
use crate::types::{Evict, PresenceShutdownError, SyncFrame, PRESENCE_TOPIC, SHUTDOWN_LIMIT};
use bytes::Bytes;
use futures_util::stream::{FuturesUnordered, StreamExt};
use kxed_fabric::{AckError, Dest, NodeId, TopicId, KIND_PRESENCE_EVICT, KIND_PRESENCE_SYNC};
use parking_lot::Mutex;
use std::sync::atomic::Ordering;
use std::time::Duration;
use tokio::task::JoinHandle;
use tokio::time::Instant as TokioInstant;

impl PresenceRuntime {
    pub async fn drain(&self) -> Result<(), PresenceShutdownError> {
        self.drain_for(SHUTDOWN_LIMIT).await
    }

    pub async fn drain_for(&self, timeout: Duration) -> Result<(), PresenceShutdownError> {
        self.drain_until(cleanup_deadline(timeout)).await
    }

    async fn drain_until(&self, deadline: TokioInstant) -> Result<(), PresenceShutdownError> {
        self.begin_shutdown();
        let _lifecycle = tokio::time::timeout_at(deadline, self.lifecycle.lock())
            .await
            .map_err(|_| PresenceShutdownError::Timeout)?;
        if self.drained.load(Ordering::Acquire) {
            return Ok(());
        }
        let revision = self.drain_local_bindings(deadline).await?;
        // 有对端被放弃时不标记完成：它若只是断线，连接恢复后再次 drain 或 shutdown 会补发最终 Empty。
        if self.send_final_empty_snapshot(revision, deadline).await? == FinalEmpty::Settled {
            self.drained.store(true, Ordering::Release);
        }
        Ok(())
    }

    async fn drain_local_bindings(
        &self,
        deadline: TokioInstant,
    ) -> Result<u64, PresenceShutdownError> {
        let local = self.fabric.local_id();
        let generation = self.fabric.local_generation();
        self.conns.clear();
        let entries = self.fabric.presence().owner_entries(local);

        let mut rejected = 0_u64;
        for (index, (uid, _)) in entries.into_iter().enumerate() {
            if index % 256 == 0 {
                if TokioInstant::now() >= deadline {
                    return Err(PresenceShutdownError::FinalSnapshot(
                        "shutdown deadline elapsed while draining bindings".to_string(),
                    ));
                }
                tokio::task::yield_now().await;
            }
            let Some(entry) = self.fabric.presence().get_owner(&uid, local) else {
                continue;
            };
            let evict = Evict {
                uid,
                node: entry.node.0,
                generation,
                seq: self.next_sequence(),
            };
            let payload = postcard::to_allocvec(&evict).map_err(|error| {
                PresenceShutdownError::FinalSnapshot(format!("Evict encode failed: {error}"))
            })?;
            self.apply_evict_value(evict).map_err(|reject| {
                PresenceShutdownError::FinalSnapshot(format!(
                    "local Presence Evict was rejected: {reject:?}"
                ))
            })?;
            if self
                .fabric
                .tell(
                    Dest::Topic(TopicId(Bytes::from_static(PRESENCE_TOPIC))),
                    KIND_PRESENCE_EVICT,
                    Bytes::from(payload),
                )
                .is_err()
            {
                rejected += 1;
            }
        }
        if rejected > 0 {
            tracing::warn!(
                rejected,
                "presence shutdown Evict required final snapshot repair"
            );
        }
        Ok(self.next_sequence())
    }

    async fn send_final_empty_snapshot(
        &self,
        revision: u64,
        deadline: TokioInstant,
    ) -> Result<FinalEmpty, PresenceShutdownError> {
        let frame = SyncFrame::Empty {
            node: self.fabric.local_id().0,
            generation: self.fabric.local_generation(),
            revision,
        };
        let payload = postcard::to_allocvec(&frame)
            .map(Bytes::from)
            .map_err(|error| {
                PresenceShutdownError::FinalSnapshot(format!("Empty encode failed: {error}"))
            })?;
        let local = self.fabric.local_id();
        let mut sends = self
            .fabric
            .live_node_generations()
            .into_iter()
            // 已宣告离开或已发来本代最终 Empty 的对端不会再消费快照，membership 只是还没判死它。
            .filter(|(peer, generation)| *peer != local && !self.peer_finished(*peer, *generation))
            .map(|(peer, generation)| {
                self.send_final_empty_to_peer(peer, generation, payload.clone(), deadline)
            })
            .collect::<FuturesUnordered<_>>();
        let mut errors = Vec::new();
        let mut outcome = FinalEmpty::Settled;
        while let Some(result) = sends.next().await {
            // 一个对端永久拒绝，不能取消其他对端仍在原预算内的快照发送和重试。
            match result {
                Ok(FinalEmpty::Settled) => {}
                Ok(FinalEmpty::Abandoned) => outcome = FinalEmpty::Abandoned,
                Err(error) => errors.push(error),
            }
        }
        match errors.len() {
            0 => Ok(outcome),
            1 => Err(errors.pop().expect("one Presence peer error")),
            _ => Err(PresenceShutdownError::Multiple(
                errors.into_iter().map(|error| error.to_string()).collect(),
            )),
        }
    }

    async fn send_final_empty_to_peer(
        &self,
        peer: NodeId,
        generation: u64,
        payload: Bytes,
        deadline: TokioInstant,
    ) -> Result<FinalEmpty, PresenceShutdownError> {
        let mut retry = FrameRetry::new(peer);
        let (mut attempted, mut answered) = (false, false);
        loop {
            let remaining = deadline.saturating_duration_since(TokioInstant::now());
            if remaining.is_zero() {
                // 末次退避可能一直睡到 deadline，期间对端宣告离开或换代仍算完成。
                if self.peer_released(peer, generation) {
                    return Ok(FinalEmpty::Settled);
                }
                if attempted && !answered {
                    // 被 SIGKILL 或断电的对端在 membership 判死前一直如此；它若还活着，membership 移出本机时自己清掉本机路由。
                    tracing::warn!(%peer, "presence final snapshot abandoned: the peer neither acknowledged nor announced its departure before the shutdown deadline");
                    return Ok(FinalEmpty::Abandoned);
                }
                return Err(PresenceShutdownError::FinalSnapshot(format!(
                    "peer {peer}: shutdown deadline elapsed"
                )));
            }
            let result = self
                .fabric
                .tell_acked(
                    Dest::Node(peer),
                    KIND_PRESENCE_SYNC,
                    payload.clone(),
                    remaining,
                )
                .await;
            match result {
                Ok(()) => return Ok(FinalEmpty::Settled),
                Err(AckError::Closed) if !self.fabric.is_running() => {
                    return Err(PresenceShutdownError::FinalSnapshot(format!(
                        "peer {peer}: local Fabric closed"
                    )));
                }
                // Empty 的 generation/revision 允许重复接纳；session 中断不证明远端旧路由已清理。对端入站关闭回的
                // Closed 先于它的 Departing 到达，同样等到它宣告离开或换代。
                Err(
                    error @ (AckError::Busy
                    | AckError::Overloaded
                    | AckError::PeerDead
                    | AckError::Interrupted
                    | AckError::Timeout
                    | AckError::Closed),
                ) => {
                    // 整个窗口里回过一次 Busy、Overloaded 或 Closed 的对端就活着，到期照旧报错；
                    // 只看最后一次会把持续拒收、末次恰好等到期限的活对端当成崩溃放弃。
                    attempted = true;
                    answered |= matches!(
                        error,
                        AckError::Busy | AckError::Overloaded | AckError::Closed
                    );
                    // 宣告过 Departing 或发来过本代 Empty 的对端已自行清理；被 membership 移出或换代的对端从空表重建，
                    // 移出视图时 departed 记录也一并收走，只看它会一直重试到 deadline。
                    if self.peer_released(peer, generation) {
                        return Ok(FinalEmpty::Settled);
                    }
                    let remaining = deadline.saturating_duration_since(TokioInstant::now());
                    tokio::time::sleep(retry.next_delay(remaining)).await;
                }
                Err(error) => {
                    return Err(PresenceShutdownError::FinalSnapshot(format!(
                        "peer {peer}: {error:?}"
                    )));
                }
            }
        }
    }

    fn peer_finished(&self, peer: NodeId, generation: u64) -> bool {
        self.fabric.has_peer_departed(peer) || self.peer_drained(peer, generation)
    }

    fn peer_released(&self, peer: NodeId, generation: u64) -> bool {
        self.peer_finished(peer, generation)
            || self.fabric.live_node_generation(peer) != Some(generation)
    }

    pub async fn shutdown(&self) -> Result<(), PresenceShutdownError> {
        self.shutdown_for(SHUTDOWN_LIMIT).await
    }

    pub async fn shutdown_for(&self, timeout: Duration) -> Result<(), PresenceShutdownError> {
        let deadline = cleanup_deadline(timeout);
        // 取走 handle 的调用方完成或归还它之前，后继 shutdown 不能把空槽当成已经退出。
        let _owner = tokio::time::timeout_at(deadline, self.shutdown_owner.lock())
            .await
            .map_err(|_| PresenceShutdownError::Timeout)?;
        let task = self
            .task
            .lock()
            .take()
            .map(|task| AbortOnDropPresenceTask::new(task, &self.task));
        let drain = self.drain_until(deadline).await;
        let task = match task {
            Some(task) => task.finish(deadline).await,
            None => Ok(()),
        };
        combine_presence_shutdown(drain, task)
    }

    pub fn abort(&self) {
        self.begin_shutdown();
        self.conns.clear();
        self.fabric.presence().evict_node(self.fabric.local_id());
        if let Some(task) = self.task.lock().as_ref() {
            task.abort();
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum FinalEmpty {
    /// 对端接纳了最终 Empty，或已宣告离开、被 membership 移出、换代。
    Settled,
    /// 到期时对端既没应答也没宣告离开，这一轮放弃它。
    Abandoned,
}

struct AbortOnDropPresenceTask<'a> {
    task: Option<JoinHandle<()>>,
    owner: &'a Mutex<Option<JoinHandle<()>>>,
}

impl<'a> AbortOnDropPresenceTask<'a> {
    fn new(task: JoinHandle<()>, owner: &'a Mutex<Option<JoinHandle<()>>>) -> Self {
        Self {
            task: Some(task),
            owner,
        }
    }

    async fn finish(mut self, deadline: TokioInstant) -> Result<(), PresenceShutdownError> {
        let remaining = deadline.saturating_duration_since(TokioInstant::now());
        let task = self.task.as_mut().expect("presence task");
        match tokio::time::timeout(remaining, &mut *task).await {
            Ok(Ok(())) => {
                self.task.take();
                Ok(())
            }
            Ok(Err(error)) if error.is_cancelled() => {
                self.task.take();
                Ok(())
            }
            Ok(Err(error)) => {
                self.task.take();
                Err(PresenceShutdownError::Task(error.to_string()))
            }
            Err(_) => {
                task.abort();
                let _ = task.await;
                self.task.take();
                Err(PresenceShutdownError::Timeout)
            }
        }
    }
}

impl Drop for AbortOnDropPresenceTask<'_> {
    fn drop(&mut self) {
        if let Some(task) = self.task.take() {
            task.abort();
            // abort 只是请求取消，handle 必须留给后续 shutdown 等待实际析构。
            *self.owner.lock() = Some(task);
        }
    }
}

fn cleanup_deadline(timeout: Duration) -> TokioInstant {
    TokioInstant::now().checked_add(timeout).unwrap_or_else(|| {
        // 超大窗口复用 Tokio duration timer 的远期 deadline，不能在实际清理前 panic。
        tokio::time::sleep(timeout).deadline()
    })
}

impl Drop for PresenceRuntime {
    fn drop(&mut self) {
        self.closed.store(true, Ordering::Release);
        self.close_notify.notify_waiters();
        self.conns.clear();
        self.fabric.presence().evict_node(self.fabric.local_id());
        if let Some(task) = self.task.get_mut().take() {
            task.abort();
        }
    }
}

fn combine_presence_shutdown(
    drain: Result<(), PresenceShutdownError>,
    task: Result<(), PresenceShutdownError>,
) -> Result<(), PresenceShutdownError> {
    match (drain, task) {
        (Ok(()), Ok(())) => Ok(()),
        (Err(error), Ok(())) | (Ok(()), Err(error)) => Err(error),
        (Err(drain), Err(task)) => Err(PresenceShutdownError::Multiple(vec![
            drain.to_string(),
            task.to_string(),
        ])),
    }
}
