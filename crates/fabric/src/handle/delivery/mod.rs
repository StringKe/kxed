mod ask;
mod node;
mod topic;
mod user;
pub(super) mod user_fanout;

use super::{boot_inner, FabricHandle};
use crate::config::{ConfigError, FabricConfig};
use crate::types::{
    allows_tell_tag, AckErr, AskErr, Dest, Envelope, EnvelopeParts, MailboxHandler,
    NodeCapabilities, NodeId, Reject, ReplyParts,
};
use crate::{TaskAdmissionGates, TaskLoadSnapshot};
use bytes::Bytes;
use std::future::Future;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::watch;

impl FabricHandle {
    pub async fn local_only(handler: Arc<dyn MailboxHandler>) -> Self {
        let config = FabricConfig::from_vars(|_| None).expect("default config");
        boot_inner(config, handler, false, Arc::new(|| true))
            .await
            .expect("local-only Fabric")
    }

    pub async fn boot(
        config: FabricConfig,
        handler: Arc<dyn MailboxHandler>,
    ) -> Result<Self, ConfigError> {
        boot_inner(config, handler, true, Arc::new(|| true)).await
    }

    pub async fn boot_gated<F>(
        config: FabricConfig,
        handler: Arc<dyn MailboxHandler>,
        accepting: F,
    ) -> Result<Self, ConfigError>
    where
        F: Fn() -> bool + Send + Sync + 'static,
    {
        boot_inner(config, handler, true, Arc::new(accepting)).await
    }

    /// 定向 `Dest::Node` 在本机对该 peer 的在途出站达到上限时立刻 `Reject::Busy`，
    /// framework 不排队也不等待信用；`Dest::Topic` 扇出只在全部成员都失败时 Busy。
    /// 一次向 N 个 peer 扇出的调用方必须自己限制并发，并把 `Busy` 当退避信号。
    pub fn tell(&self, dest: Dest, kind: u16, payload: Bytes) -> Result<(), Reject> {
        let envelope = Envelope {
            id: self.next_id(),
            corr: 0,
            kind,
            dest,
            payload,
            want_ack: false,
            source: None,
            source_generation: None,
            route_applied: false,
        };
        self.tell_env(envelope)
    }

    #[doc(hidden)]
    pub fn tell_segmented(
        &self,
        dest: Dest,
        kind: u16,
        metadata: Bytes,
        payload: Bytes,
    ) -> Result<(), Reject> {
        let envelope = Envelope {
            id: self.next_id(),
            corr: 0,
            kind,
            dest,
            payload,
            want_ack: false,
            source: None,
            source_generation: None,
            route_applied: false,
        };
        let dest = envelope.dest.clone();
        let parts = match EnvelopeParts::segmented(envelope, metadata) {
            Ok(parts) => parts,
            Err(error) => return self.record_tell_result(&dest, Err(error)),
        };
        if self.inner.closed.load(Ordering::Acquire) {
            return self.record_tell_result(&dest, Err(Reject::Closed));
        }
        match &dest {
            Dest::Local => self.local_tell_parts(parts),
            Dest::Node(node) if *node == self.inner.local_id => self.local_tell_parts(parts),
            Dest::Node(peer) => {
                let result = self.remote_enqueue_parts(*peer, parts);
                self.record_tell_result(&dest, result)
            }
            Dest::User(_) | Dest::Topic(_) => self.record_tell_result(&dest, Err(Reject::NoRoute)),
        }
    }

    /// 非 Event kind 带非零 tag 时在发送前以 `NoRoute` 拒绝：放行后对端解码失败会关闭整条 session。
    #[doc(hidden)]
    pub fn tell_tagged(
        &self,
        dest: Dest,
        kind: u16,
        tag: [u8; 16],
        payload: Bytes,
    ) -> Result<(), Reject> {
        if tag != [0; 16] && !allows_tell_tag(kind) {
            return self.record_tell_result(&dest, Err(Reject::NoRoute));
        }
        let envelope = Envelope {
            id: self.next_id(),
            corr: u128::from_le_bytes(tag),
            kind,
            dest,
            payload,
            want_ack: false,
            source: None,
            source_generation: None,
            route_applied: false,
        };
        self.tell_env(envelope)
    }

    /// 只接收本 handle 用 `next_id` 生成的 envelope：id 唯一才能保证 ack 槽不被覆盖、对端不因 id 0 断开。
    fn tell_env(&self, envelope: Envelope) -> Result<(), Reject> {
        self.admit_tell(&envelope)?;
        match &envelope.dest {
            Dest::Local => self.local_tell(envelope),
            Dest::Node(node) if *node == self.inner.local_id => self.local_tell(envelope),
            Dest::Node(peer) => self.remote_tell(*peer, envelope),
            Dest::User(uid) => {
                let uid = uid.clone();
                self.tell_user(uid, envelope)
            }
            Dest::Topic(topic) => {
                let topic = topic.clone();
                self.tell_topic(topic, envelope).map(drop)
            }
        }
    }

    /// 可选 QoS：remote exact-route admission 与 mailbox enqueue 完成后返回。
    pub async fn tell_acked(
        &self,
        dest: Dest,
        kind: u16,
        payload: Bytes,
        deadline: Duration,
    ) -> Result<(), AckErr> {
        let envelope = Envelope {
            id: self.next_id(),
            corr: 0,
            kind,
            dest,
            payload,
            want_ack: true,
            source: None,
            source_generation: None,
            route_applied: false,
        };
        self.tell_env_acked(envelope, deadline).await
    }

    async fn tell_env_acked(
        &self,
        mut envelope: Envelope,
        deadline: Duration,
    ) -> Result<(), AckErr> {
        if self.envelope_too_large(&envelope) {
            self.inner.metrics.record_reject(Reject::TooLarge);
            return Err(AckErr::TooLarge);
        }
        // 零 deadline 没有对应的 Reject 原因；它和 Busy 一样是发送前立刻拒绝、从未入队。
        if deadline.is_zero() {
            self.inner.metrics.record_tell_busy(&envelope.dest);
            return Err(AckErr::Timeout);
        }
        if self.inner.closed.load(Ordering::Acquire) {
            self.inner.metrics.record_reject(Reject::Closed);
            return Err(AckErr::Closed);
        }
        envelope.want_ack = true;
        match &envelope.dest {
            Dest::Local => self.local_tell(envelope).map_err(Into::into),
            Dest::Node(node) if *node == self.inner.local_id => {
                self.local_tell(envelope).map_err(Into::into)
            }
            Dest::Node(peer) => self.remote_tell_acked(*peer, envelope, deadline).await,
            Dest::User(uid) => {
                let uid = uid.clone();
                self.tell_user_acked(uid, envelope, deadline).await
            }
            Dest::Topic(topic) => {
                let topic = topic.clone();
                self.tell_topic_acked(topic, envelope, deadline).await
            }
        }
    }

    /// 与 `tell` 同一条背压规则：peer 在途上限打满时立刻 `AskErr::Busy`，
    /// ask table 满时 `AskErr::Overloaded`，都不排队。结局能否重发用
    /// `AskErr::is_never_delivered` / `is_backpressure` / `may_have_executed` 判定。
    pub fn ask(
        &self,
        dest: Dest,
        kind: u16,
        payload: Bytes,
        deadline: Duration,
    ) -> impl Future<Output = Result<Bytes, AskErr>> {
        let handle = self.clone();
        async move { handle.ask_inner(dest, kind, payload, deadline).await }
    }

    #[doc(hidden)]
    pub fn ask_segmented(
        &self,
        dest: Dest,
        kind: u16,
        metadata: Bytes,
        payload: Bytes,
        deadline: Duration,
    ) -> impl Future<Output = Result<ReplyParts, AskErr>> {
        let handle = self.clone();
        async move {
            handle
                .ask_parts_inner(dest, kind, metadata, payload, deadline)
                .await
        }
    }

    /// member truth 来自 chitchat，绝不来自 opportunistic TCP session table。
    pub fn live_nodes(&self) -> Vec<NodeId> {
        let mut nodes = vec![self.inner.local_id];
        nodes.extend(self.inner.members.load().keys().copied());
        nodes.sort();
        nodes.dedup();
        nodes
    }

    /// 返回 membership 当前为每个 live node 接受的 generation。
    pub fn live_node_generations(&self) -> Vec<(NodeId, u64)> {
        let mut nodes = vec![(self.inner.local_id, self.inner.generation)];
        nodes.extend(
            self.inner
                .members
                .load()
                .values()
                .map(|peer| (peer.id, peer.generation)),
        );
        nodes.sort_by_key(|(node, _)| *node);
        nodes.dedup_by_key(|(node, _)| *node);
        nodes
    }

    pub fn live_node_generation(&self, node: NodeId) -> Option<u64> {
        if node == self.inner.local_id {
            Some(self.inner.generation)
        } else {
            self.inner
                .members
                .load()
                .get(&node)
                .map(|peer| peer.generation)
        }
    }

    pub fn subscribe_membership(&self) -> watch::Receiver<u64> {
        if let Some(sender) = self.inner.membership_epoch_tx.lock().as_ref() {
            return sender.subscribe();
        }
        let (_, receiver) = watch::channel(self.inner.membership_epoch.load(Ordering::Acquire));
        receiver
    }

    pub fn eligible_task_executors(&self) -> Vec<NodeId> {
        self.eligible_nodes(NodeCapabilities::TASK_EXECUTION)
    }

    #[doc(hidden)]
    /// 仅返回 accepting 本机，或 generation 与 capabilities 匹配的当前已连接执行节点。
    /// session 断线或 membership generation 变化后，节点立即从结果中消失。
    pub fn eligible_task_loads(&self) -> Vec<(NodeId, u32)> {
        self.eligible_task_load_snapshot().as_slice().to_vec()
    }

    /// 返回当前可用 Task 执行节点的固定容量负载快照。
    pub fn eligible_task_load_snapshot(&self) -> TaskLoadSnapshot {
        let members = self.inner.members.load();
        let sessions = self.inner.sessions.lock();
        let mut routes = TaskLoadSnapshot::new();
        for peer in members.values() {
            let Some(session) = sessions.get(&peer.id) else {
                continue;
            };
            if peer.accepting
                && peer.work_intake
                && peer.task_gates.contains(TaskAdmissionGates::EXTERNAL_ROOT)
                && peer.capabilities.contains(NodeCapabilities::TASK_EXECUTION)
                && !session.is_closed()
                && session.generation == peer.generation
                && session.capabilities == peer.capabilities
                && session.peer_accepting()
            {
                routes.insert((peer.id, peer.queue_depth));
            }
        }
        if self.local_task_eligible() {
            routes.insert((self.inner.local_id, self.queue_depth()));
        }
        routes
    }

    /// 本机是新 dispatch 与新 Task 执行的候选：执行能力之外还要求 intake 未关闭。
    #[doc(hidden)]
    pub fn local_task_eligible(&self) -> bool {
        self.local_task_capable() && self.work_intake_open()
    }

    /// 本机仍能执行：drain 期间 intake 已关但 accepting 仍真，没有别的候选时调用方可以回落本机。
    #[doc(hidden)]
    pub fn local_task_capable(&self) -> bool {
        self.is_accepting()
            && self
                .task_admission_gates()
                .contains(TaskAdmissionGates::EXTERNAL_ROOT)
            && self
                .inner
                .capabilities
                .contains(NodeCapabilities::TASK_EXECUTION)
    }

    pub fn eligible_task_schedulers(&self) -> Vec<NodeId> {
        self.eligible_nodes(NodeCapabilities::TASK_SCHEDULING)
    }

    #[doc(hidden)]
    pub fn with_eligible_task_schedulers<R>(&self, select: impl FnOnce(&[NodeId]) -> R) -> R {
        self.with_eligible(NodeCapabilities::TASK_SCHEDULING, select)
    }
}
