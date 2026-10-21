use super::{departed_in_view, FabricHandle};
use crate::metrics::Metrics;
use crate::session::PresenceTable;
use crate::types::{NodeId, ProcessCapabilities, Reject, Uid};
use crate::TaskAdmissionGates;
use bytes::Bytes;
use std::net::SocketAddr;
use std::sync::atomic::Ordering;
use std::sync::Arc;

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("local push hook is already installed on this FabricHandle")]
pub struct LocalPushError;

impl FabricHandle {
    pub fn local_id(&self) -> NodeId {
        self.inner.local_id
    }

    pub fn local_generation(&self) -> u64 {
        self.inner.generation
    }

    pub fn capabilities(&self) -> ProcessCapabilities {
        self.inner.capabilities
    }

    #[doc(hidden)]
    pub fn task_admission_gates(&self) -> TaskAdmissionGates {
        TaskAdmissionGates::from_bits(self.inner.task_gates.load(Ordering::Acquire))
            .expect("stored Task admission gates")
    }

    #[doc(hidden)]
    pub fn set_task_admission_gates(&self, gates: TaskAdmissionGates) {
        let previous = self.inner.task_gates.swap(gates.bits(), Ordering::AcqRel);
        if previous == gates.bits() {
            return;
        }
        let epoch = self.inner.membership_epoch.fetch_add(1, Ordering::AcqRel) + 1;
        if let Some(sender) = self.inner.membership_epoch_tx.lock().as_ref() {
            sender.send_replace(epoch);
        }
    }

    /// 只能安装一次，返回 false 表示已有判定在役。判定每次读取时求值，mesh 每个 tick 把结果发布为 gossip kv。
    #[doc(hidden)]
    pub fn set_work_intake<F>(&self, open: F) -> bool
    where
        F: Fn() -> bool + Send + Sync + 'static,
    {
        self.inner.work_intake.set(Arc::new(open)).is_ok()
    }

    /// 本机是否接纳新的 dispatch 与 Task 执行路由。未安装判定时恒为 true。
    #[doc(hidden)]
    pub fn is_work_intake_open(&self) -> bool {
        self.inner.work_intake.get().is_none_or(|open| open())
    }

    /// `node` 当前是否接纳新的 dispatch 与 Task 执行路由，对端读 gossip 投影，不在投影里的记 false。
    #[doc(hidden)]
    pub fn is_work_intake_open_on(&self, node: NodeId) -> bool {
        if node == self.inner.local_id {
            return self.is_work_intake_open();
        }
        self.inner
            .members
            .load()
            .get(&node)
            .is_some_and(|peer| peer.work_intake)
    }

    pub fn metrics(&self) -> &Metrics {
        self.inner.metrics.as_ref()
    }

    pub fn render_metrics(&self) -> String {
        let sessions = self.inner.sessions.lock();
        let mismatched = sessions
            .values()
            .filter(|session| !session.is_closed() && session.has_shape_mismatch())
            .count();
        let mut credits: Vec<_> = sessions
            .iter()
            .filter(|(_, session)| !session.is_closed())
            .map(|(peer, session)| (*peer, session.outbound_credit()))
            .collect();
        let metrics = &self.inner.metrics;
        metrics
            .sessions
            .store(credits.len() as u64, Ordering::Relaxed);
        metrics
            .wire_shape_mismatch_peers
            .store(mismatched as u64, Ordering::Relaxed);
        drop(sessions);
        credits.sort_by_key(|(peer, _)| *peer);
        let mut rendered = metrics.render(&credits);
        let presence = &self.inner.presence;
        rendered
            .push_str("# HELP kxed_presence_uids Uids with a presence route known to this node.\n");
        rendered.push_str("# TYPE kxed_presence_uids gauge\n");
        rendered.push_str(&format!("kxed_presence_uids {}\n", presence.len()));
        rendered.push_str(
            "# HELP kxed_presence_uid_bytes Bytes held by uid keys in the presence table.\n",
        );
        rendered.push_str("# TYPE kxed_presence_uid_bytes gauge\n");
        rendered.push_str(&format!(
            "kxed_presence_uid_bytes {}\n",
            presence.uid_bytes()
        ));
        rendered.push_str("# HELP kxed_presence_admission_reject_total Presence routes refused because route slots or the uid byte budget ran out.\n");
        rendered.push_str("# TYPE kxed_presence_admission_reject_total counter\n");
        rendered.push_str(&format!(
            "kxed_presence_admission_reject_total {}\n",
            presence.admission_reject_total()
        ));
        rendered
    }

    pub fn cluster_advertise(&self) -> Option<SocketAddr> {
        *self.inner.listener.lock()
    }

    pub fn gossip_advertise(&self) -> Option<SocketAddr> {
        *self.inner.gossip_addr.lock()
    }

    /// 实际绑定的 cluster TCP 地址，供进程把端口 0 分到的端口写进地址文件；local-only 为 None。
    #[doc(hidden)]
    pub fn cluster_bound(&self) -> Option<SocketAddr> {
        self.inner.bound.get().map(|(cluster, _)| *cluster)
    }

    /// 实际绑定的 gossip UDP 地址，含义同 `cluster_bound`。
    #[doc(hidden)]
    pub fn gossip_bound(&self) -> Option<SocketAddr> {
        self.inner.bound.get().map(|(_, gossip)| *gossip)
    }

    pub fn is_running(&self) -> bool {
        !self.inner.closed.load(Ordering::Acquire)
    }

    /// 越过 `MAX_NODES` 只让放置面 fail-closed（`DegradedReason::OverLimit`），
    /// 不关连接面：HTTP/WebSocket/TCP/UDP 与本机 Task 不依赖候选集一致性，
    /// 把它们一起 503 会让第 33 个进程上线即打掉整个大区。
    pub fn is_accepting(&self) -> bool {
        self.is_running()
            && (self.inner.accepting)()
            && !self.inner.task_failed.load(Ordering::Acquire)
    }

    pub fn is_ready(&self) -> bool {
        self.is_accepting()
    }

    /// 不等 Resident kind：它们服务到 ResidentPlugin 自己的 drain，由它排空。
    pub async fn wait_mailbox_inbound_idle(&self) {
        self.inner.inbound.wait_mailbox_idle().await;
    }

    pub fn is_under_node_limit(&self) -> bool {
        !self.inner.over_capacity.load(Ordering::Acquire)
    }

    /// 把活节点数高水位复位到当前规模并返回复位后的值。优雅退出的对端已自动扣除；
    /// crash 缩容后由运维调用，否则 undersized 告警一直亮着。刻意不做基于时间的
    /// 自动衰减：长分区里自动衰减会把高水位悄悄降回来，少数派一侧的告警随之消失。
    pub fn reset_peak_live_nodes(&self) -> u64 {
        let departed = departed_in_view(&self.inner, &self.inner.members.load());
        let live = self.inner.metrics.live_nodes.load(Ordering::Relaxed) as usize;
        let nodes = live.saturating_sub(departed).max(1) as u64;
        self.inner
            .peak_observed_nodes
            .store(nodes, Ordering::Release);
        self.inner
            .metrics
            .peak_live_nodes
            .store(nodes, Ordering::Relaxed);
        nodes
    }

    pub fn task_failures(&self) -> Vec<String> {
        self.inner.task_failures.lock().clone()
    }

    /// Fabric 自有 task 终局失败后返回：service 提前退出、任一 owned task 或 session task panic、
    /// 本机 Ask 执行器失败。失败不可恢复，本机从此不再 ready，宿主应据此进入终局退出。
    pub async fn task_failure(&self) {
        let mut signal = self.inner.task_failure_signal.subscribe();
        let _ = signal.wait_for(|failed| *failed).await;
    }

    /// 宿主终局退出路径的测试入口：按真实失败路径记录一次 Fabric task 失败。
    #[cfg(any(test, feature = "testing"))]
    #[doc(hidden)]
    pub fn inject_task_failure(&self, message: &str) {
        super::lifecycle::tasks::record_task_failure(&self.inner, message.to_owned());
    }

    /// 本机 uid 投递出口在 handle 生命周期内只能安装一次，第二个安装者拿到错误而不是替换在役出口。
    pub fn set_local_push<F>(&self, hook: F) -> Result<(), LocalPushError>
    where
        F: Fn(&Uid, u16, u128, Bytes) -> Result<(), Reject> + Send + Sync + 'static,
    {
        self.inner
            .local_push
            .set(Arc::new(hook))
            .map_err(|_| LocalPushError)
    }

    pub fn set_queue_depth(&self, count: u32) {
        self.inner.queue_depth.store(count, Ordering::Relaxed);
    }

    pub fn queue_depth(&self) -> u32 {
        self.inner.queue_depth.load(Ordering::Relaxed)
    }

    pub fn set_connection_count(&self, count: u64) {
        self.inner.connection_count.store(count, Ordering::Relaxed);
        self.inner
            .metrics
            .connections
            .store(count, Ordering::Relaxed);
    }

    pub fn connection_count(&self) -> u64 {
        self.inner.connection_count.load(Ordering::Relaxed)
    }

    pub fn presence(&self) -> &PresenceTable {
        &self.inner.presence
    }

    pub fn session_count(&self) -> usize {
        self.inner
            .sessions
            .lock()
            .values()
            .filter(|session| !session.is_closed())
            .count()
    }

    #[doc(hidden)]
    pub fn session_task_count(&self) -> usize {
        self.inner
            .sessions
            .lock()
            .values()
            .filter(|session| !session.is_closed())
            .map(|session| session.task_count())
            .sum()
    }

    pub fn chitchat_live(&self) -> u64 {
        self.inner.metrics.live_nodes.load(Ordering::Relaxed)
    }

    #[cfg(any(test, feature = "testing"))]
    #[cfg_attr(docsrs, doc(cfg(feature = "testing")))]
    pub fn pause_peer(&self, peer: NodeId, pause: bool) {
        if let Some(session) = self.inner.sessions.lock().get(&peer) {
            session.pause_app(pause);
        }
    }

    #[cfg(any(test, feature = "testing"))]
    #[cfg_attr(docsrs, doc(cfg(feature = "testing")))]
    pub fn pause_all_peers(&self, pause: bool) {
        for session in self.inner.sessions.lock().values() {
            session.pause_app(pause);
        }
    }

    /// membership 与当前 session 都已看到对端 accepting；只看 session 数的测试会撞上同步前的 Busy 窗口。
    #[doc(hidden)]
    pub fn is_peer_accepting(&self, peer: NodeId) -> bool {
        let member = self
            .inner
            .members
            .load()
            .get(&peer)
            .is_some_and(|member| member.accepting);
        member
            && self
                .inner
                .sessions
                .lock()
                .get(&peer)
                .is_some_and(|session| !session.is_closed() && session.peer_accepting())
    }

    pub fn outbound_credit(&self, peer: NodeId) -> u32 {
        self.inner
            .sessions
            .lock()
            .get(&peer)
            .map(|session| session.outbound_credit())
            .unwrap_or(0)
    }
}
