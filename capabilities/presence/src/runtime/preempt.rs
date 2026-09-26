use super::*;

/// 被抢占连接的 sink。`FrameSink::close` 是第三方实现，可能阻塞或回调 Presence，
/// 所以只在 mutation 与 apply 锁都释放之后关闭。
#[must_use]
#[derive(Default)]
pub(crate) struct Preempted(Vec<Arc<dyn FrameSink>>);

impl Preempted {
    pub(crate) fn close(self) {
        if self.0.is_empty() {
            return;
        }
        tracing::info!(
            preempted = self.0.len(),
            "single connection gate closed superseded connections"
        );
        for sink in self.0 {
            sink.close();
        }
    }
}

impl PresenceRuntime {
    /// 单登录闸门：开启后同一 uid 在全集群至多保留一条连接，后到的 bind 抢占先到的。
    /// 默认关闭，因为多端同时在线是既有合法形态；开启后旧连接不再是「留着但收不到帧」，
    /// 而是被所在进程主动 close。
    pub fn set_single_connection(&self, enabled: bool) {
        self.single_connection.store(enabled, Ordering::Release);
    }

    pub fn single_connection(&self) -> bool {
        self.single_connection.load(Ordering::Acquire)
    }

    /// 抢占本进程上同一 uid 的其余连接。跨进程语义靠既有 Presence 广播闭环：
    /// 新 owner 的 KIND_PRESENCE_PUT 与全量 snapshot 的 Entry 都会在旧 owner 进程上落到这里，
    /// 因此不需要新增 wire kind，也不依赖旧连接所在进程主动轮询。
    pub(crate) fn preempt_local(&self, uid: &Uid, keep: Option<ConnId>) -> Preempted {
        if !self.single_connection() {
            return Preempted::default();
        }
        Preempted(self.conns.take_preempted(uid, keep))
    }

    /// 远端成为 canonical owner 时的抢占入口。必须复查 canonical route：
    /// Put 与 snapshot Entry 都可能在 LWW 比较中落败而不改路由，那时本机连接仍然有效。
    pub(crate) fn preempt_for_owner(&self, uid: &Uid, owner: NodeId) -> Preempted {
        if owner == self.fabric.local_id() {
            return Preempted::default();
        }
        if self.fabric.presence().get_owner(uid, owner).is_none() {
            return Preempted::default();
        }
        self.preempt_local(uid, None)
    }

    /// 抢占者离开或死亡后 canonical route 被删除，本机被抢占的旧连接还在却收不到远端推送；
    /// N=1 下同一 uid 只要还有连接就可达，这里为这类 uid 重新发布本机 route，N>1 保持同一语义。
    /// 只有远端 route 顶替过本机 route 才会出现孤儿；从未接纳远端 route 时跳过全量扫描。
    pub(crate) fn reclaim_orphaned_routes(&self) {
        if !self.remote_routes_seen.load(Ordering::Acquire) {
            return;
        }
        for uid in self.conns.live_uids() {
            if self.fabric.presence().get(&uid).is_some() {
                continue;
            }
            let mutation = self.mutation.lock();
            if self.closed.load(Ordering::Acquire)
                || self.fabric.presence().get(&uid).is_some()
                || !self.conns.has_live(&uid)
                || self.owner_routes_full(&uid)
            {
                continue;
            }
            let put = Put {
                uid,
                node: self.fabric.local_id().0,
                generation: self.fabric.local_generation(),
                seq: self.next_sequence(),
            };
            let Ok(payload) = postcard::to_allocvec(&put) else {
                continue;
            };
            if self.apply_put_value(put).is_err() {
                continue;
            }
            self.change_revision.fetch_add(1, Ordering::Release);
            self.publish_presence(&mutation, KIND_PRESENCE_PUT, Bytes::from(payload));
        }
    }
}
