use super::{current_version, Preempted, PresenceRuntime};
use crate::types::{Evict, Put, SyncFrame, MAX_SEQUENCE_LEAD};
use kxed_fabric::{NodeId, Reject, Uid};
use parking_lot::MutexGuard;
use std::sync::atomic::Ordering;

impl PresenceRuntime {
    /// LWW sequence 是混合逻辑时钟：高位跟随本次变更的墙钟毫秒，低位在同毫秒内递增，
    /// 并吸收已观测到的远端 sequence，因此不依赖进程启动时刻，也不依赖跨主机时钟同步。
    pub(crate) fn next_sequence(&self) -> u64 {
        let wall = self.wall_sequence();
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

    /// 时钟只吸收不回退，接纳任意远端值会让一帧 u64::MAX 把全集群时钟钉在上限，
    /// 此后每次 Put/Evict 都分到同一个 sequence 并被 revision 闸门丢弃。
    pub(super) fn sequence_admissible(&self, sequence: u64) -> bool {
        sequence <= self.wall_sequence().saturating_add(sequence_lead())
    }

    /// 墙钟被拨快超过领先上限又被拨回后，本机 sequence 高出任何时钟正常的对端能接纳的值，
    /// 这些值从未被对端接纳，于是把时钟和本机 route 重新编号到当前墙钟，再请求全量快照。
    /// 对端对本机的 revision 闸门只记录过被接纳的值，重新编号后的帧照常胜出 LWW。
    pub(super) fn rebase_runaway_clock(&self) -> bool {
        if self.sequence_admissible(self.seq.load(Ordering::Acquire)) {
            return false;
        }
        let mutation = self.mutation.lock();
        let apply = self.apply.lock();
        let wall = self.wall_sequence();
        if self.sequence_admissible(self.seq.load(Ordering::Acquire)) {
            return false;
        }
        self.seq.store(wall, Ordering::Release);
        let local = self.fabric.local_id();
        self.owner_versions.lock().remove(&local);
        let presence = self.fabric.presence();
        let generation = self.fabric.local_generation();
        let mut lost = Vec::new();
        for (uid, seq) in presence.owner_entries(local) {
            if seq <= wall || !presence.evict(&uid, local, seq) {
                continue;
            }
            if let Err(reject) = presence.put(uid, local, generation, self.next_sequence()) {
                lost.push(reject);
            }
        }
        // 日志 sink 可能阻塞，不能在持有 mutation 与 apply 锁时写。
        drop((apply, mutation));
        for reject in lost {
            tracing::error!(
                ?reject,
                "presence route lost while renumbering a runaway clock"
            );
        }
        self.sync_health.record_clock_rebase();
        self.request_recovery();
        true
    }

    pub(super) fn request_recovery(&self) {
        self.recovery_revision.fetch_add(1, Ordering::Release);
        self.sync_health.record_resync_request();
    }

    #[cfg(test)]
    pub(crate) fn recovery_revision(&self) -> u64 {
        self.recovery_revision.load(Ordering::Acquire)
    }

    #[cfg(test)]
    pub(crate) fn recovery_requested_for(&self, peer: NodeId) -> bool {
        self.recovery_peers.lock().contains(&peer)
    }

    /// 只有漏投的对端缺这次 mutation，其余对端继续靠增量与周期全量，不必陪着重收整份快照。
    pub(super) fn request_peer_recovery(&self, peers: Vec<NodeId>) {
        self.recovery_peers.lock().extend(peers);
        self.sync_health.record_resync_request();
    }

    /// 本进程持有的 canonical route 条数就是它快照声明的 count，超过接收端上限会让整份快照被拒；
    /// 新 uid 在这里被挡住，已由本进程持有的 uid 重绑不受影响。
    pub(super) fn owner_routes_full(&self, uid: &Uid) -> bool {
        let presence = self.fabric.presence();
        let local = self.fabric.local_id();
        presence.get_owner(uid, local).is_none()
            && presence.owner_count(local) as u64 >= self.max_owner_routes()
    }

    /// `presence.max_owner_routes`：本机 bind 与对端快照校验共用，所以集群内必须一致。
    pub(crate) fn set_max_owner_routes(&self, routes: u64) {
        self.max_owner_routes.store(routes, Ordering::Release);
    }

    pub(super) fn max_owner_routes(&self) -> u64 {
        self.max_owner_routes.load(Ordering::Acquire)
    }

    pub(super) fn live_generation(&self, node: NodeId) -> Option<u64> {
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
        let version = current_version(&mut versions, node, generation);
        if revision <= version.revision {
            return Ok(false);
        }
        apply()?;
        version.revision = revision;
        Ok(true)
    }

    pub(crate) fn apply_put_value(&self, put: Put) -> Result<(), Reject> {
        let preempted = {
            let apply = self.apply.lock();
            self.apply_put_under(&apply, put)?
        };
        preempted.close();
        Ok(())
    }

    /// 本机 bind 把连接登记与本机 route 写入放在同一次 apply 锁内，
    /// 否则中间接纳的远端 Put 会把刚登记、随后按 LWW 胜出的本机连接一起抢占掉。
    pub(super) fn apply_put_under(
        &self,
        _apply: &MutexGuard<'_, ()>,
        put: Put,
    ) -> Result<Preempted, Reject> {
        let node = NodeId(put.node);
        let uid = put.uid.clone();
        self.observe_sequence(put.seq);
        let accepted = self.accept_event(node, put.generation, put.seq, || {
            self.fabric
                .presence()
                .put(put.uid, node, put.generation, put.seq)
        })?;
        if !accepted {
            return Ok(Preempted::default());
        }
        self.note_remote_route(&uid, node);
        Ok(self.preempt_for_owner(&uid, node))
    }

    pub(crate) fn apply_evict_value(&self, evict: Evict) -> Result<(), Reject> {
        let _apply = self.apply.lock();
        let node = NodeId(evict.node);
        self.observe_sequence(evict.seq);
        let accepted = self.accept_event(node, evict.generation, evict.seq, || {
            self.fabric.presence().evict(&evict.uid, node, evict.seq);
            Ok(())
        })?;
        // 本机不接收自己的快照，tombstone 只为远端 owner 记录。
        if accepted && node != self.fabric.local_id() {
            if let Some(version) = self.owner_versions.lock().get_mut(&node) {
                version.record_evict(&evict.uid, evict.seq);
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
        SyncFrame::Disconnect { seq, .. } => *seq,
        // 跟踪帧的 version 是发送方本代的变更序号，不取自混合时钟。
        SyncFrame::Topic(_) => 0,
    }
}

fn sequence_lead() -> u64 {
    (MAX_SEQUENCE_LEAD.as_millis() as u64) << 16
}

impl PresenceRuntime {
    fn wall_sequence(&self) -> u64 {
        use std::time::{SystemTime, UNIX_EPOCH};
        let millis = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis() as u64;
        #[cfg(test)]
        let millis = millis.saturating_add(self.wall_offset_ms.load(Ordering::Acquire));
        millis << 16
    }
}
