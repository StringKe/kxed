use super::PresenceRuntime;
use crate::frame::FrameSink;
use bytes::Bytes;
use kxed_fabric::{ConnId, NodeId, Uid, KIND_PRESENCE_PUT};
use std::collections::HashSet;
use std::sync::atomic::Ordering;
use std::sync::Arc;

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
        // 被顶掉的客户端若自动重连，又会顶掉新连接；1008 让遵守 close code 的客户端停在这里。
        for sink in self.0 {
            sink.close_with(kxed_core::CloseReason::PolicyViolation);
        }
    }
}

impl PresenceRuntime {
    /// 单登录闸门：后到的 bind 抢占先到的，旧连接由它所在的进程按本进程开关 close，
    /// 所以只有全部进程都开启时，同一 uid 在全集群才至多保留一条连接。
    /// 默认关闭，因为多端同时在线是既有合法形态。
    pub fn set_single_connection(&self, enabled: bool) {
        self.single_connection.store(enabled, Ordering::Release);
    }

    pub fn is_single_connection(&self) -> bool {
        self.single_connection.load(Ordering::Acquire)
    }

    /// 抢占本进程上同一 uid 的其余连接。跨进程语义靠既有 Presence 广播闭环：
    /// 新 owner 的 KIND_PRESENCE_PUT 与全量 snapshot 的 Entry 都会在旧 owner 进程上落到这里，
    /// 因此不需要新增 wire kind，也不依赖旧连接所在进程主动轮询。
    pub(crate) fn preempt_local(&self, uid: &Uid, keep: Option<ConnId>) -> Preempted {
        if !self.is_single_connection() {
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

    /// 只有远端 route 顶替本机仍有活连接的 uid 才可能产生孤儿，记下这些 uid 供 reclaim 复查。
    /// 集合以本进程 route 上限为界，溢出时退回一次全量扫描。
    pub(super) fn note_remote_route(&self, uid: &Uid, node: NodeId) {
        if node == self.fabric.local_id()
            || self.fabric.presence().get_owner(uid, node).is_none()
            || !self.conns.has_live(uid)
        {
            return;
        }
        self.note_displaced(uid);
    }

    fn note_displaced(&self, uid: &Uid) {
        let mut displaced = self.displaced.lock();
        if self.admits_displaced(&displaced, uid) {
            // 来帧的 uid 是读缓冲切片，复制一份避免集合钉住整块缓冲。
            displaced.insert(Uid(Bytes::copy_from_slice(&uid.0)));
        }
    }

    fn keep_displaced(&self, uid: Uid) {
        let mut displaced = self.displaced.lock();
        if self.admits_displaced(&displaced, &uid) {
            displaced.insert(uid);
        }
    }

    fn admits_displaced(&self, displaced: &HashSet<Uid>, uid: &Uid) -> bool {
        if displaced.contains(uid) {
            return false;
        }
        if displaced.len() as u64 >= self.max_owner_routes() {
            self.displaced_overflow.store(true, Ordering::Release);
            return false;
        }
        true
    }

    /// 抢占者离开或死亡后 canonical route 被删除，本机被抢占的旧连接还在却收不到远端推送；
    /// N=1 下同一 uid 只要还有连接就可达，这里为这类 uid 重新发布本机 route，N>1 保持同一语义。
    /// 返回本轮复查的 uid 数。
    pub(crate) fn reclaim_orphaned_routes(&self) -> usize {
        let candidates: Vec<Uid> = if self.displaced_overflow.swap(false, Ordering::AcqRel) {
            self.displaced.lock().clear();
            self.conns.live_uids()
        } else {
            self.displaced.lock().drain().collect()
        };
        let checked = candidates.len();
        for uid in candidates {
            if !self.reclaim_route(&uid) && self.conns.has_live(&uid) {
                self.keep_displaced(uid);
            }
        }
        checked
    }

    /// 返回 `false` 表示 uid 仍被远端 route 顶替或本轮未能重发，下一轮继续复查。
    fn reclaim_route(&self, uid: &Uid) -> bool {
        let local = self.fabric.local_id();
        if let Some(entry) = self.fabric.presence().get(uid) {
            return entry.node == local;
        }
        let mutation = self.mutation.lock();
        if self.closed.load(Ordering::Acquire) || !self.conns.has_live(uid) {
            return true;
        }
        if let Some(entry) = self.fabric.presence().get(uid) {
            return entry.node == local;
        }
        if self.owner_routes_full(uid) {
            return false;
        }
        let put = self.local_put(uid.clone());
        let Ok(payload) = postcard::to_allocvec(&put) else {
            return false;
        };
        if self.apply_put_value(put).is_err() {
            return false;
        }
        let published = self.publish_presence(&mutation, KIND_PRESENCE_PUT, Bytes::from(payload));
        drop(mutation);
        published.settle(self);
        true
    }
}
