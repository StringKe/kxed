use super::*;

impl PresenceRuntime {
    /// LWW sequence 是混合逻辑时钟：高位跟随本次变更的墙钟毫秒，低位在同毫秒内递增，
    /// 并吸收已观测到的远端 sequence，因此不依赖进程启动时刻，也不依赖跨主机时钟同步。
    pub(crate) fn next_sequence(&self) -> u64 {
        let wall = wall_sequence();
        let mut current = self.seq.load(Ordering::Relaxed);
        loop {
            let next = current.saturating_add(1).max(wall);
            match self
                .seq
                .compare_exchange_weak(current, next, Ordering::AcqRel, Ordering::Relaxed)
            {
                Ok(_) => return next,
                Err(observed) => current = observed,
            }
        }
    }

    /// 观测到的每一个远端 sequence 都抬高本地时钟，让「已知旧 owner 的新 bind」必然胜出。
    pub(crate) fn observe_sequence(&self, seq: u64) {
        self.seq.fetch_max(seq, Ordering::AcqRel);
    }

    pub(super) fn request_recovery(&self) {
        self.recovery_revision.fetch_add(1, Ordering::Release);
        self.sync_health.resync_requested();
    }

    /// 本进程持有的 canonical route 条数就是它快照声明的 count，超过接收端上限会让整份快照被拒；
    /// 新 uid 在这里被挡住，已由本进程持有的 uid 重绑不受影响。
    pub(super) fn owner_routes_full(&self, uid: &Uid) -> bool {
        let presence = self.fabric.presence();
        let local = self.fabric.local_id();
        presence.get_owner(uid, local).is_none()
            && presence.owner_count(local) as u64 >= PRESENCE_OWNER_ROUTE_CAPACITY
    }

    fn live_generation(&self, node: NodeId) -> Option<u64> {
        self.fabric.live_node_generation(node)
    }

    fn accept_event<F>(
        &self,
        node: NodeId,
        generation: u64,
        revision: u64,
        apply: F,
    ) -> Result<bool, Reject>
    where
        F: FnOnce() -> Result<(), Reject>,
    {
        if self.live_generation(node) != Some(generation) {
            return Ok(false);
        }
        let mut versions = self.owner_versions.lock();
        let version = versions.entry(node).or_insert(OwnerVersion {
            generation,
            revision: 0,
        });
        if version.generation != generation {
            *version = OwnerVersion {
                generation,
                revision: 0,
            };
        }
        if revision <= version.revision {
            return Ok(false);
        }
        apply()?;
        version.revision = revision;
        Ok(true)
    }

    pub(crate) fn apply_put_value(&self, put: Put) -> Result<(), Reject> {
        self.apply_put_locked(put)?.close();
        Ok(())
    }

    fn apply_put_locked(&self, put: Put) -> Result<Preempted, Reject> {
        let _apply = self.apply.lock();
        let node = NodeId(put.node);
        let uid = put.uid.clone();
        self.observe_sequence(put.seq);
        let accepted = self.accept_event(node, put.generation, put.seq, || {
            self.fabric.presence().put(put.uid, node, put.seq)
        })?;
        Ok(if accepted {
            self.preempt_for_owner(&uid, node)
        } else {
            Preempted::default()
        })
    }

    pub(crate) fn apply_evict_value(&self, evict: Evict) -> Result<(), Reject> {
        let _apply = self.apply.lock();
        let node = NodeId(evict.node);
        self.observe_sequence(evict.seq);
        self.accept_event(node, evict.generation, evict.seq, || {
            self.fabric.presence().evict(&evict.uid, node, evict.seq);
            Ok(())
        })?;
        Ok(())
    }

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

    pub(crate) fn apply_sync_frame(&self, frame: SyncFrame) -> Result<(), Reject> {
        let mut preempted = Preempted::default();
        let applied = self.apply_sync_locked(frame, &mut preempted);
        preempted.close();
        applied
    }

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
                let version = versions.entry(node).or_insert(OwnerVersion {
                    generation,
                    revision: 0,
                });
                if version.generation != generation {
                    *version = OwnerVersion {
                        generation,
                        revision: 0,
                    };
                }
                if revision < version.revision {
                    return Ok(());
                }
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
                if self
                    .owner_versions
                    .lock()
                    .get(&node)
                    .is_some_and(|version| {
                        version.generation == generation && version.revision > revision
                    })
                {
                    self.pending_syncs.lock().remove(&node);
                    return Ok(());
                }
                let mut pending = self.pending_syncs.lock();
                let Some(state) = pending.get_mut(&node) else {
                    return Ok(());
                };
                if state.generation != generation
                    || state.revision != revision
                    || state.seen >= state.expected
                {
                    pending.remove(&node);
                    self.request_recovery();
                    return Err(Reject::Busy);
                }
                let route_uid = uid.clone();
                if let Err(reject) = self
                    .fabric
                    .presence()
                    .sync_owner_entry(uid, node, seq, revision)
                {
                    pending.remove(&node);
                    self.request_recovery();
                    return Err(reject);
                }
                state.seen += 1;
                drop(pending);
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
                if self
                    .owner_versions
                    .lock()
                    .get(&node)
                    .is_some_and(|version| {
                        version.generation == generation && version.revision >= revision
                    })
                {
                    self.pending_syncs.lock().remove(&node);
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
                if !complete {
                    self.request_recovery();
                    return Err(Reject::Busy);
                }
                let mut versions = self.owner_versions.lock();
                let version = versions.entry(node).or_insert(OwnerVersion {
                    generation,
                    revision: 0,
                });
                if version.generation != generation {
                    *version = OwnerVersion {
                        generation,
                        revision: 0,
                    };
                }
                if version.revision > revision {
                    return Ok(());
                }
                version.revision = revision;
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
                self.pending_syncs.lock().remove(&node);
                let mut versions = self.owner_versions.lock();
                let version = versions.entry(node).or_insert(OwnerVersion {
                    generation,
                    revision: 0,
                });
                if version.generation != generation {
                    *version = OwnerVersion {
                        generation,
                        revision: 0,
                    };
                }
                if version.revision > revision {
                    return Ok(());
                }
                version.revision = revision;
                drop(versions);
                self.fabric.presence().defer_owner_sync(node, revision);
            }
        }
        Ok(())
    }
}

/// snapshot revision 与 Put/Evict 的 seq 取自同一个混合时钟，因此同样参与时钟推进。
pub(super) fn sync_frame_sequence(frame: &SyncFrame) -> u64 {
    match frame {
        SyncFrame::Begin { revision, .. }
        | SyncFrame::End { revision, .. }
        | SyncFrame::Empty { revision, .. } => *revision,
        SyncFrame::Entry { revision, seq, .. } => (*revision).max(*seq),
    }
}

/// 时钟只吸收不回退，接纳任意远端值会让一帧 u64::MAX 把全集群时钟钉在上限，
/// 此后每次 Put/Evict 都分到同一个 sequence 并被 revision 闸门丢弃。
pub(super) fn sequence_admissible(sequence: u64) -> bool {
    let lead = (MAX_SEQUENCE_LEAD.as_millis() as u64) << 16;
    sequence <= wall_sequence().saturating_add(lead)
}

fn wall_sequence() -> u64 {
    use std::time::{SystemTime, UNIX_EPOCH};
    let millis = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64;
    millis << 16
}
