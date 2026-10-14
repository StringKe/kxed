//! 成员跟踪的本机变更、对端帧接纳与 membership 清理。全部状态在一把锁里，变更序号的分配与入队同在锁内，
//! 对端因此按序号顺序收到增量帧；成员变化也在锁内按发生顺序入队，出锁后合帧串行交给宿主。

mod diff;
mod replica;
mod send;
mod table;
#[cfg(test)]
mod tests;

use super::PresenceRuntime;
use crate::members::{validate, TopicMembersError};
use crate::tracking::{
    validate_item, TopicFrame, TopicPresence, TopicPresenceListener, Tracked, MAX_TRACKED_PRESENCES,
};
use crate::types::{SyncFrame, PRESENCE_TOPIC};
use bytes::Bytes;
use kxed_fabric::{ConnId, NodeId, Reject, TopicId, Uid, KIND_PRESENCE_SYNC};
use replica::{Replica, Update};
use std::collections::{HashMap, HashSet};
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::Instant;
use table::{Changes, Table};

#[derive(Default)]
pub(crate) struct Tracking {
    table: Table,
    /// 本机这一代跟踪表的变更序号，对端按它发现漏投。
    version: u64,
    conns: HashMap<u64, HashSet<String>>,
    replicas: HashMap<NodeId, Replica>,
    /// 增量没有入队或请求过快照的对端，下一个 reconcile tick 发整份快照。
    snapshot_due: HashSet<NodeId>,
    resend_all: bool,
    /// 本机副本落后、需要向其索要快照的进程。
    requests: HashSet<NodeId>,
    digest_at: Option<Instant>,
    /// 还没交给宿主的成员变化，按发生顺序排列。
    pending: Changes,
}

impl Tracking {
    fn apply_remote(
        &mut self,
        node: NodeId,
        generation: u64,
        frame: TopicFrame,
        now: Instant,
        changes: &mut Changes,
    ) {
        if let TopicFrame::Request { .. } = frame {
            self.snapshot_due.insert(node);
            return;
        }
        let Tracking {
            table,
            replicas,
            requests,
            ..
        } = self;
        let replica = replicas
            .entry(node)
            .or_insert_with(|| Replica::new(generation));
        if replica.generation != generation {
            table.drop_node(node, changes);
            *replica = Replica::new(generation);
        }
        match frame {
            TopicFrame::Track { version, item, .. } => {
                replica.update(table, node, Update::Track(version, item), changes)
            }
            TopicFrame::Untrack {
                version,
                topic,
                conn,
                ..
            } => replica.update(table, node, Update::Untrack(version, topic, conn), changes),
            TopicFrame::Digest { version, .. } => replica.digest(version),
            TopicFrame::Begin { version, count, .. } => replica.begin(version, count),
            TopicFrame::Entries { version, items, .. } => replica.entries(version, items),
            TopicFrame::End { version, count, .. } => {
                replica.end(table, node, version, count, changes)
            }
            TopicFrame::Request { .. } => {}
        }
        if replica.wants_snapshot(now) {
            requests.insert(node);
        }
    }
}

impl PresenceRuntime {
    /// 宿主在接受连接之前登记一次；已有 listener 时原样退回参数，保留先登记的那个。
    pub fn set_presence_listener(
        &self,
        listener: Arc<dyn TopicPresenceListener>,
    ) -> Result<(), Arc<dyn TopicPresenceListener>> {
        self.presence_listener.set(listener)
    }

    /// 把连接 `conn` 以 `uid` 和 JSON 元数据 `meta` 登记为 `topic` 的成员，同一 (topic, conn) 再次调用时更新元数据。
    /// # Errors
    /// 空 topic 或空 uid `NoRoute`，超长 `TooLarge`，`meta` 不是 JSON `Encode`，本进程条目已满 `Busy`，已关闭 `Closed`。
    pub fn track(&self, topic: &str, conn: ConnId, uid: Uid, meta: Bytes) -> Result<(), Reject> {
        validate_item(topic, &uid, &meta)?;
        let mut guard = self.tracking.lock();
        if self.closed.load(Ordering::Acquire) {
            return Err(Reject::Closed);
        }
        let tracking = &mut *guard;
        let local = self.fabric.local_id();
        if !tracking.table.holds(local, topic, conn.0)
            && tracking.table.owned_len(local) >= MAX_TRACKED_PRESENCES
        {
            return Err(Reject::Busy);
        }
        let generation = self.fabric.local_generation();
        tracking.version += 1;
        let item = Tracked {
            topic: topic.to_owned(),
            conn: conn.0,
            uid,
            meta,
        };
        let frame = TopicFrame::Track {
            node: local.0,
            generation,
            version: tracking.version,
            item: item.clone(),
        };
        let mut changes = Vec::new();
        tracking.table.upsert(local, generation, item, &mut changes);
        tracking
            .conns
            .entry(conn.0)
            .or_default()
            .insert(topic.to_owned());
        self.publish_tracking(tracking, frame);
        self.queue_changes(tracking, changes);
        drop(guard);
        self.deliver_changes();
        Ok(())
    }

    /// 撤销 `conn` 在 `topic` 里的登记；没有登记或 runtime 已关闭时什么也不做。
    pub fn untrack(&self, topic: &str, conn: ConnId) {
        {
            let mut guard = self.tracking.lock();
            if self.closed.load(Ordering::Acquire) {
                return;
            }
            self.untrack_locked(&mut guard, topic, conn.0);
        }
        self.deliver_changes();
    }

    /// 连接关闭时撤销它在全部 topic 里的登记。
    pub fn untrack_connection(&self, conn: ConnId) {
        {
            let mut guard = self.tracking.lock();
            if self.closed.load(Ordering::Acquire) {
                return;
            }
            let Some(topics) = guard.conns.remove(&conn.0) else {
                return;
            };
            for topic in topics {
                self.untrack_locked(&mut guard, &topic, conn.0);
            }
        }
        self.deliver_changes();
    }

    /// 读本进程持有的全集群跟踪副本，不发网络请求；`limit` 取 1..=`MAX_TOPIC_MEMBERS`。runtime 关闭后返回空结果。
    /// # Errors
    /// topic 名或 `limit` 越界，与 `topic_members` 同一组错误。
    pub fn topic_presence(
        &self,
        topic: &str,
        limit: usize,
    ) -> Result<TopicPresence, TopicMembersError> {
        validate(topic, limit)?;
        if self.closed.load(Ordering::Acquire) {
            return Ok(TopicPresence::default());
        }
        Ok(self.tracking.lock().table.presence(topic, limit))
    }

    /// 对端跟踪帧的接纳入口。发送方不是本代 live 成员时丢弃，它的条目由 membership 清理负责。
    pub(crate) fn apply_topic_frame(&self, frame: TopicFrame) {
        let (node, generation) = frame.identity();
        let node = NodeId(node);
        if node == self.fabric.local_id() || self.live_generation(node) != Some(generation) {
            return;
        }
        let mut guard = self.tracking.lock();
        if self.closed.load(Ordering::Acquire) {
            return;
        }
        let mut changes = Vec::new();
        guard.apply_remote(node, generation, frame, Instant::now(), &mut changes);
        self.queue_changes(&mut guard, changes);
        drop(guard);
        self.deliver_changes();
    }

    /// 进程离开 membership 或换代后，本机副本里它名下的成员随之离开。
    pub(in crate::runtime) fn prune_tracking(&self, live: &HashMap<NodeId, u64>) {
        let mut guard = self.tracking.lock();
        let mut changes = Vec::new();
        let Tracking {
            table,
            replicas,
            snapshot_due,
            requests,
            ..
        } = &mut *guard;
        replicas.retain(|node, replica| {
            let alive = live.get(node) == Some(&replica.generation);
            if !alive {
                table.drop_node(*node, &mut changes);
            }
            alive
        });
        snapshot_due.retain(|node| live.contains_key(node));
        requests.retain(|node| live.contains_key(node));
        self.queue_changes(&mut guard, changes);
        drop(guard);
        self.deliver_changes();
    }

    fn untrack_locked(&self, tracking: &mut Tracking, topic: &str, conn: u64) {
        let local = self.fabric.local_id();
        if !tracking.table.holds(local, topic, conn) {
            return;
        }
        if let Some(topics) = tracking.conns.get_mut(&conn) {
            topics.remove(topic);
            if topics.is_empty() {
                tracking.conns.remove(&conn);
            }
        }
        tracking.version += 1;
        let frame = TopicFrame::Untrack {
            node: local.0,
            generation: self.fabric.local_generation(),
            version: tracking.version,
            topic: topic.to_owned(),
            conn,
        };
        let mut changes = Vec::new();
        tracking.table.remove(local, topic, conn, &mut changes);
        self.publish_tracking(tracking, frame);
        self.queue_changes(tracking, changes);
    }

    /// 没有入队的对端在下一个 tick 收到整份快照；整体被拒时全部对端都补发。
    fn publish_tracking(&self, tracking: &mut Tracking, frame: TopicFrame) {
        let Ok(payload) = postcard::to_allocvec(&SyncFrame::Topic(frame)) else {
            tracking.resend_all = true;
            return;
        };
        let topic = TopicId(Bytes::from_static(PRESENCE_TOPIC));
        match self
            .fabric
            .tell_topic_missed(topic, KIND_PRESENCE_SYNC, Bytes::from(payload))
        {
            Ok(missed) => tracking.snapshot_due.extend(missed),
            Err(_) => tracking.resend_all = true,
        }
    }

    /// 在跟踪锁内调用，入队顺序就是发生顺序；没有登记宿主时不留存。
    fn queue_changes(&self, tracking: &mut Tracking, changes: Changes) {
        if self.presence_listener.get().is_some() {
            tracking.pending.extend(changes);
        }
    }

    /// 出锁后调用。同一时刻只有一个线程投递，抢不到投递权的调用方把变化留给正在投递的线程；
    /// 投递方放下投递权后再查一次队列，补上它放下之前入队、却没抢到投递权的变化。
    fn deliver_changes(&self) {
        let Some(listener) = self.presence_listener.get() else {
            return;
        };
        loop {
            {
                let Some(_turn) = self.presence_delivery.try_lock() else {
                    return;
                };
                loop {
                    let changes = std::mem::take(&mut self.tracking.lock().pending);
                    if changes.is_empty() {
                        break;
                    }
                    for diff in diff::merge(changes) {
                        listener.presence_changed(&diff);
                    }
                }
            }
            if self.tracking.lock().pending.is_empty() {
                return;
            }
        }
    }
}
