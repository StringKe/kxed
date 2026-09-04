use super::*;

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
                departed.push(*node);
            }
            live.get(node)
                .is_some_and(|generation| *generation == version.generation)
        });
        self.pending_syncs.lock().retain(|node, pending| {
            if stale(node, pending.generation) {
                departed.push(*node);
            }
            live.get(node)
                .is_some_and(|generation| *generation == pending.generation)
        });
        departed.sort_unstable();
        departed.dedup();
        // Entry 守卫与节点判死之间有一个 mailbox 排队窗口，窗口内被重建的路由在这里兜底清掉，
        // 否则死 owner 的路由再无清理来源，push 会恒 NoRoute 且不再走收敛广播。
        for node in departed {
            self.fabric.presence().evict_node(node);
        }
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

    async fn reconcile_once(&self, synced: &mut HashMap<NodeId, SyncedPeer>) {
        let _lifecycle = self.lifecycle.lock().await;
        if self.closed.load(Ordering::Acquire) {
            return;
        }
        self.sweep_owner_routes().await;
        let live: HashMap<_, _> = self.fabric.live_node_generations().into_iter().collect();
        self.prune_remote_state(&live);
        synced.retain(|node, state| {
            live.get(node)
                .is_some_and(|generation| *generation == state.generation)
        });

        let change_revision = self.change_revision.load(Ordering::Acquire);
        let recovery_revision = self.recovery_revision.load(Ordering::Acquire);
        let due: Vec<_> = live
            .iter()
            .filter(|(node, _)| **node != self.fabric.local_id())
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
        let completed = self.send_snapshot(&due, revision, entries.as_slice()).await;
        let authoritative = self.change_revision.load(Ordering::Acquire) == change_revision
            && self.recovery_revision.load(Ordering::Acquire) == recovery_revision;
        for (peer, generation) in completed {
            if authoritative {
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
        self.retain_sync_peers(&mut active, &mut scratch, &begin, false)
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
            self.retain_sync_peers(&mut active, &mut scratch, &payload, false)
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
        self.retain_sync_peers(&mut active, &mut scratch, &end, true)
            .await;
        active
    }

    async fn retain_sync_peers(
        &self,
        peers: &mut Vec<(NodeId, u64)>,
        scratch: &mut Vec<(NodeId, u64)>,
        payload: &Bytes,
        ack_end: bool,
    ) {
        scratch.clear();
        let mut sends = FuturesUnordered::new();
        for (peer, generation) in peers.drain(..) {
            sends.push(async move {
                let accepted = self.send_sync_payload(peer, payload, ack_end).await;
                (peer, generation, accepted)
            });
        }
        while let Some((peer, generation, accepted)) = sends.next().await {
            if accepted {
                scratch.push((peer, generation));
            }
        }
        std::mem::swap(peers, scratch);
    }

    async fn send_sync_payload(&self, peer: NodeId, payload: &Bytes, ack_end: bool) -> bool {
        let started = Instant::now();
        loop {
            if self.closed.load(Ordering::Acquire) {
                return false;
            }
            if ack_end {
                let result = tokio::select! {
                    result = self.fabric.tell_acked(
                        Dest::Node(peer),
                        KIND_PRESENCE_SYNC,
                        payload.clone(),
                        END_ACK_DEADLINE,
                    ) => result,
                    _ = self.close_notify.notified() => return false,
                };
                match result {
                    Ok(()) => return true,
                    Err(AckErr::Busy | AckErr::Overloaded)
                        if started.elapsed() < FRAME_RETRY_LIMIT =>
                    {
                        if !self.retry_delay().await {
                            return false;
                        }
                    }
                    Err(_) => return false,
                }
            }
            match self
                .fabric
                .tell(Dest::Node(peer), KIND_PRESENCE_SYNC, payload.clone())
            {
                Ok(()) => return true,
                Err(Reject::Busy) if started.elapsed() < FRAME_RETRY_LIMIT => {
                    if !self.retry_delay().await {
                        return false;
                    }
                }
                Err(Reject::TooLarge) => {
                    tracing::error!(peer = %peer, "presence snapshot frame exceeds Fabric limit");
                    return false;
                }
                Err(_) => return false,
            }
        }
    }

    async fn retry_delay(&self) -> bool {
        tokio::select! {
            _ = tokio::time::sleep(Duration::from_millis(2)) => true,
            _ = self.close_notify.notified() => false,
        }
    }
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
    loop {
        tokio::select! {
            _ = close_notify.notified() => return,
            _ = ticker.tick() => {}
        }
        let Some(runtime) = runtime.upgrade() else {
            return;
        };
        if runtime.closed.load(Ordering::Acquire) {
            return;
        }
        runtime.reconcile_once(&mut synced).await;
    }
}
