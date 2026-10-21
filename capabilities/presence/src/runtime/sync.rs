use super::state::sync_frame_sequence;
use super::{current_version, Preempted, PresenceRuntime};
use crate::types::{PendingSync, SyncFrame};
use kxed_fabric::{NodeId, Reject};

impl PresenceRuntime {
    /// 让测试可以构造「Begin 已到、owner 随后消失」的窗口，而不必放宽 pending_syncs 的可见性。
    #[cfg(test)]
    pub(crate) fn seed_pending_sync(&self, node: NodeId, generation: u64, revision: u64) {
        self.pending_syncs.lock().insert(
            node,
            PendingSync {
                generation,
                revision,
                expected: 1,
                seen: 0,
            },
        );
    }

    /// Empty 只由 drain 发出，而 drain 先关闭本代 runtime 且不可逆：发过 Empty 的这一代不再服务任何路由，
    /// 本机的最终 Empty 不必再送达它，也就不依赖它关 session 前的 Departing 能否被本机读到。
    fn record_peer_drained(&self, node: NodeId, generation: u64) {
        let mut drained = self.drained_peers.lock();
        drained.retain(|peer, recorded| self.live_generation(*peer) == Some(*recorded));
        drained.insert(node, generation);
    }

    pub(super) fn peer_drained(&self, node: NodeId, generation: u64) -> bool {
        self.drained_peers.lock().get(&node) == Some(&generation)
    }

    pub(crate) fn apply_sync_frame(&self, frame: SyncFrame) -> Result<(), Reject> {
        if let SyncFrame::Disconnect {
            node,
            generation,
            seq,
            uid,
            code,
        } = frame
        {
            self.observe_sequence(seq);
            return self.apply_disconnect(NodeId(node), generation, &uid, code);
        }
        if let SyncFrame::Topic(frame) = frame {
            self.apply_topic_frame(frame);
            return Ok(());
        }
        let mut preempted = Preempted::default();
        let applied = self.apply_sync_locked(frame, &mut preempted);
        preempted.close();
        applied
    }

    /// 快照期间到达的更新 Put/Evict 不作废本轮快照：Entry 按 LWW 合并，
    /// 被更新 Evict 删除的 uid 由 tombstone 挡住，End 只清扫 seq 不大于快照 revision 的 route。
    fn apply_sync_locked(&self, frame: SyncFrame, preempted: &mut Preempted) -> Result<(), Reject> {
        let _apply = self.apply.lock();
        self.observe_sequence(sync_frame_sequence(&frame));
        match frame {
            SyncFrame::Begin {
                node,
                generation,
                revision,
                count,
            } => {
                let node = NodeId(node);
                if self.live_generation(node) != Some(generation) {
                    return Ok(());
                }
                let mut versions = self.owner_versions.lock();
                let version = current_version(&mut versions, node, generation);
                if !version.admits_snapshot(revision) {
                    return Ok(());
                }
                version.begin_snapshot(revision);
                drop(versions);
                let mut pending = self.pending_syncs.lock();
                if pending
                    .get(&node)
                    .is_none_or(|current| revision >= current.revision)
                {
                    pending.insert(
                        node,
                        PendingSync {
                            generation,
                            revision,
                            expected: count,
                            seen: 0,
                        },
                    );
                }
            }
            SyncFrame::Entry {
                node,
                generation,
                revision,
                uid,
                seq,
            } => {
                let node = NodeId(node);
                // owner 已死或已换代时，mailbox 里排队的 Entry 不得把它的路由重建回来；
                // 返回 Ok 与同 snapshot 的 Begin/End/Empty 早退一致，不触发 recovery 风暴。
                if self.live_generation(node) != Some(generation) {
                    self.pending_syncs.lock().remove(&node);
                    return Ok(());
                }
                let (admitted, evicted) = match self.owner_versions.lock().get(&node) {
                    Some(version) if version.generation == generation => (
                        version.admits_snapshot(revision),
                        version.evicted_since(&uid, seq),
                    ),
                    _ => (true, false),
                };
                let mut pending = self.pending_syncs.lock();
                if !admitted {
                    pending.remove(&node);
                    return Ok(());
                }
                let Some(state) = pending.get_mut(&node) else {
                    return Ok(());
                };
                if state.generation != generation
                    || state.revision != revision
                    || state.seen >= state.expected
                {
                    pending.remove(&node);
                    return Err(Reject::Busy);
                }
                if evicted {
                    state.seen += 1;
                    return Ok(());
                }
                let route_uid = uid.clone();
                if let Err(reject) = self
                    .fabric
                    .presence()
                    .sync_owner_entry(uid, node, generation, seq, revision)
                {
                    pending.remove(&node);
                    return Err(reject);
                }
                state.seen += 1;
                drop(pending);
                self.note_remote_route(&route_uid, node);
                *preempted = self.preempt_for_owner(&route_uid, node);
            }
            SyncFrame::End {
                node,
                generation,
                revision,
                count,
            } => {
                let node = NodeId(node);
                if self.live_generation(node) != Some(generation) {
                    return Ok(());
                }
                let complete = self
                    .pending_syncs
                    .lock()
                    .remove(&node)
                    .is_some_and(|state| {
                        state.generation == generation
                            && state.revision == revision
                            && state.expected == count
                            && state.seen == count
                    });
                let mut versions = self.owner_versions.lock();
                let version = current_version(&mut versions, node, generation);
                // 缺的是 owner -> 本机方向，只能由 owner 下一轮重发；本机反向重发补不了。
                // 回 NoRoute 而不是 Busy：同一 revision 的 End 重发必然再失败，不能被当成拥塞做帧级重试。
                if !complete || !version.admits_snapshot(revision) {
                    drop(versions);
                    self.sync_health.record_resync_request();
                    return Err(Reject::NoRoute);
                }
                version.complete_snapshot(revision);
                drop(versions);
                self.fabric.presence().defer_owner_sync(node, revision);
            }
            SyncFrame::Empty {
                node,
                generation,
                revision,
            } => {
                let node = NodeId(node);
                if self.live_generation(node) != Some(generation) {
                    return Ok(());
                }
                self.record_peer_drained(node, generation);
                self.pending_syncs.lock().remove(&node);
                let mut versions = self.owner_versions.lock();
                let version = current_version(&mut versions, node, generation);
                if revision < version.completed_snapshot() {
                    return Ok(());
                }
                version.complete_snapshot(revision);
                drop(versions);
                self.fabric.presence().defer_owner_sync(node, revision);
            }
            SyncFrame::Disconnect { .. } | SyncFrame::Topic(_) => {
                unreachable!("handled before the snapshot state machine")
            }
        }
        Ok(())
    }
}
