use super::sync_backoff::SyncBackoff;
use super::*;
use std::future::Future;

impl PresenceRuntime {
    fn snapshot(&self) -> (u64, Vec<(Uid, u64)>) {
        let revision = {
            let _mutation = self.mutation.lock();
            self.next_sequence()
        };
        let entries = self.fabric.presence().owner_entries(self.fabric.local_id());
        (revision, entries)
    }

    fn prune_remote_state(&self, live: &HashMap<NodeId, u64>) {
        let local = self.fabric.local_id();
        let mut departed = Vec::new();
        let stale = |node: &NodeId, generation: u64| {
            *node != local && !live.get(node).is_some_and(|current| *current == generation)
        };
        self.owner_versions.lock().retain(|node, version| {
            if stale(node, version.generation) {
                departed.push((*node, version.generation));
            }
            live.get(node)
                .is_some_and(|generation| *generation == version.generation)
        });
        self.pending_syncs.lock().retain(|node, pending| {
            if stale(node, pending.generation) {
                departed.push((*node, pending.generation));
            }
            live.get(node)
                .is_some_and(|generation| *generation == pending.generation)
        });
        departed.sort_unstable();
        departed.dedup();
        // Entry 守卫与节点判死之间有一个 mailbox 排队窗口，窗口内按该代重建的路由在这里兜底清掉；
        // 只清该代，同一 NodeId 新一代已写入的路由不受影响。
        for (node, generation) in departed {
            self.fabric.presence().evict_generation(node, generation);
        }
        self.sync_health.retain_live(live);
    }

    /// snapshot 收尾的 stale route 清扫在这里分批执行，因此不占用 Fabric session reader。
    pub(crate) async fn sweep_owner_routes(&self) {
        while self.fabric.presence().sweep_owner_sync(OWNER_SWEEP_BATCH) {
            if self.closed.load(Ordering::Acquire) {
                return;
            }
            tokio::task::yield_now().await;
        }
    }

    async fn maintain(&self) -> HashMap<NodeId, u64> {
        self.sweep_owner_routes().await;
        let live: HashMap<_, _> = self.fabric.live_node_generations().into_iter().collect();
        self.prune_remote_state(&live);
        self.reclaim_orphaned_routes();
        live
    }

    /// 慢而未死的对端能把一轮快照拖到分钟级；清扫、死节点清理和孤儿 route 重发
    /// 不能跟着等整轮，发送期间按 tick 穿插执行。
    async fn while_maintaining<T>(&self, work: impl Future<Output = T>) -> T {
        let mut work = std::pin::pin!(work);
        let first = TokioInstant::now() + RECONCILE_INTERVAL;
        let mut ticker = tokio::time::interval_at(first, RECONCILE_INTERVAL);
        ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        loop {
            tokio::select! {
                output = &mut work => return output,
                _ = ticker.tick() => {
                    self.maintain().await;
                }
            }
        }
    }

    async fn reconcile_once(
        &self,
        synced: &mut HashMap<NodeId, SyncedPeer>,
        backoff: &mut SyncBackoff,
    ) {
        let _lifecycle = self.lifecycle.lock().await;
        if self.closed.load(Ordering::Acquire) {
            return;
        }
        // 对端拒收的原因已消除，退避不能再把恢复推迟到全量周期。
        if self.rebase_runaway_clock() {
            *backoff = SyncBackoff::default();
        }
        let live = self.maintain().await;
        synced.retain(|node, state| {
            live.get(node)
                .is_some_and(|generation| *generation == state.generation)
        });
        backoff.retain_live(&live);
        for peer in std::mem::take(&mut *self.recovery_peers.lock()) {
            synced.remove(&peer);
        }

        let recovery_revision = self.recovery_revision.load(Ordering::Acquire);
        let now = Instant::now();
        let due: Vec<_> = live
            .iter()
            .filter(|(node, _)| **node != self.fabric.local_id())
            .filter(|(node, generation)| !backoff.waiting(**node, **generation, now))
            .filter(|(node, generation)| {
                synced.get(node).is_none_or(|state| {
                    state.generation != **generation
                        || state.recovery_revision != recovery_revision
                        || state.completed_at.elapsed() >= FULL_SYNC_INTERVAL
                })
            })
            .map(|(node, generation)| (*node, *generation))
            .collect();
        if due.is_empty() {
            return;
        }

        let (revision, entries) = self.snapshot();
        let completed = self
            .while_maintaining(self.send_snapshot(&due, revision, entries.as_slice()))
            .await;
        // 并发的成功 mutation 由增量帧送达，接收端不会因此作废快照；漏投的对端才需要再发一轮。
        let authoritative = self.recovery_revision.load(Ordering::Acquire) == recovery_revision;
        let recovering = self.recovery_peers.lock().clone();
        if !self.closed.load(Ordering::Acquire) {
            let now = Instant::now();
            for (peer, generation) in &due {
                if !completed.iter().any(|(done, _)| done == peer) {
                    backoff.failed(*peer, *generation, now);
                }
            }
        }
        for (peer, generation) in completed {
            backoff.succeeded(peer);
            self.sync_health.completed(peer);
            if authoritative && !recovering.contains(&peer) {
                synced.insert(
                    peer,
                    SyncedPeer {
                        generation,
                        recovery_revision,
                        completed_at: Instant::now(),
                    },
                );
            } else {
                synced.remove(&peer);
            }
        }
    }

    async fn send_snapshot(
        &self,
        peers: &[(NodeId, u64)],
        revision: u64,
        entries: &[(Uid, u64)],
    ) -> Vec<(NodeId, u64)> {
        let node = self.fabric.local_id().0;
        let generation = self.fabric.local_generation();
        let count = entries.len() as u64;
        let Some(begin) = encode_sync_frame(&SyncFrame::Begin {
            node,
            generation,
            revision,
            count,
        }) else {
            return Vec::new();
        };
        let mut active = peers.to_vec();
        let mut scratch = Vec::with_capacity(peers.len());
        self.retain_sync_peers(&mut active, &mut scratch, &begin, FrameAck::Begin)
            .await;
        for (uid, seq) in entries {
            if active.is_empty() {
                return active;
            }
            let Some(payload) = encode_sync_frame(&SyncFrame::Entry {
                node,
                generation,
                revision,
                uid: uid.clone(),
                seq: *seq,
            }) else {
                return Vec::new();
            };
            self.retain_sync_peers(&mut active, &mut scratch, &payload, FrameAck::None)
                .await;
        }
        let Some(end) = encode_sync_frame(&SyncFrame::End {
            node,
            generation,
            revision,
            count,
        }) else {
            return Vec::new();
        };
        self.retain_sync_peers(&mut active, &mut scratch, &end, FrameAck::End)
            .await;
        active
    }

    async fn retain_sync_peers(
        &self,
        peers: &mut Vec<(NodeId, u64)>,
        scratch: &mut Vec<(NodeId, u64)>,
        payload: &Bytes,
        ack: FrameAck,
    ) {
        scratch.clear();
        let mut sends = FuturesUnordered::new();
        for (peer, generation) in peers.drain(..) {
            sends.push(async move {
                let sent = self.send_sync_payload(peer, payload, ack).await;
                (peer, generation, sent)
            });
        }
        while let Some((peer, generation, sent)) = sends.next().await {
            match sent {
                Ok(()) => scratch.push((peer, generation)),
                Err(Some(reason)) => self.sync_health.failed(peer, generation, reason),
                Err(None) => {}
            }
        }
        std::mem::swap(peers, scratch);
    }

    /// `Err(None)` 是本机正在关闭，不算对端同步失败。
    async fn send_sync_payload(
        &self,
        peer: NodeId,
        payload: &Bytes,
        ack: FrameAck,
    ) -> Result<(), Option<SyncFailure>> {
        let started = Instant::now();
        loop {
            // `notify_waiters` 不留许可：先登记等待再检查 `closed`，否则两步之间的关闭要等满 ack 期限。
            let mut closing = std::pin::pin!(self.close_notify.notified());
            closing.as_mut().enable();
            if self.closed.load(Ordering::Acquire) {
                return Err(None);
            }
            if ack != FrameAck::None {
                let result = tokio::select! {
                    result = self.fabric.tell_acked(
                        Dest::Node(peer),
                        KIND_PRESENCE_SYNC,
                        payload.clone(),
                        END_ACK_DEADLINE,
                    ) => result,
                    _ = closing => return Err(None),
                };
                match result {
                    Ok(()) => return Ok(()),
                    Err(AckErr::Busy | AckErr::Overloaded)
                        if started.elapsed() < FRAME_RETRY_LIMIT =>
                    {
                        if !self.retry_delay().await {
                            return Err(None);
                        }
                        continue;
                    }
                    Err(AckErr::NoRoute) if ack == FrameAck::End => {
                        return Err(Some(SyncFailure::Incomplete))
                    }
                    Err(error) => return Err(Some(SyncFailure::from_ack(error))),
                }
            }
            match self
                .fabric
                .tell(Dest::Node(peer), KIND_PRESENCE_SYNC, payload.clone())
            {
                Ok(()) => return Ok(()),
                Err(Reject::Busy) if started.elapsed() < FRAME_RETRY_LIMIT => {
                    if !self.retry_delay().await {
                        return Err(None);
                    }
                }
                Err(Reject::TooLarge) => {
                    tracing::error!(peer = %peer, "presence snapshot frame exceeds Fabric limit");
                    return Err(Some(SyncFailure::TooLarge));
                }
                Err(reject) => return Err(Some(SyncFailure::from_reject(reject))),
            }
        }
    }

    async fn retry_delay(&self) -> bool {
        let mut closing = std::pin::pin!(self.close_notify.notified());
        closing.as_mut().enable();
        if self.closed.load(Ordering::Acquire) {
            return false;
        }
        tokio::select! {
            _ = tokio::time::sleep(Duration::from_millis(2)) => true,
            _ = closing => false,
        }
    }
}

/// 身份、时钟领先与解码失败在 Begin 的 ack 上就以 `NoRoute` 暴露，
/// 同一轮的 End 通过同样的校验，它的 `NoRoute` 只剩快照不完整或已过期。
#[derive(Clone, Copy, PartialEq, Eq)]
enum FrameAck {
    None,
    Begin,
    End,
}

fn encode_sync_frame(frame: &SyncFrame) -> Option<Bytes> {
    match postcard::to_allocvec(frame) {
        Ok(payload) => Some(Bytes::from(payload)),
        Err(error) => {
            tracing::error!(error = %error, "presence snapshot encode failed");
            None
        }
    }
}

pub(super) async fn reconcile_loop(runtime: Weak<PresenceRuntime>, close_notify: Arc<Notify>) {
    let mut ticker = tokio::time::interval(RECONCILE_INTERVAL);
    ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let mut synced = HashMap::new();
    let mut backoff = SyncBackoff::default();
    loop {
        let mut closing = std::pin::pin!(close_notify.notified());
        closing.as_mut().enable();
        if runtime
            .upgrade()
            .is_none_or(|runtime| runtime.closed.load(Ordering::Acquire))
        {
            return;
        }
        tokio::select! {
            _ = closing => return,
            _ = ticker.tick() => {}
        }
        let Some(runtime) = runtime.upgrade() else {
            return;
        };
        if runtime.closed.load(Ordering::Acquire) {
            return;
        }
        runtime.reconcile_once(&mut synced, &mut backoff).await;
    }
}
