use crate::fabric::session::CloseReason;
use crate::fabric::sync::atomic::{AtomicU64, Ordering};
use crate::fabric::types::{AskError, Dest, Reject};
use kxed_utils::log_gate::WindowState;
use parking_lot::Mutex;
use std::time::{Duration, Instant};

/// 同一类 warn 每 30 秒至多一条，其余降为 debug 并计入下一条的 `suppressed`。
pub(crate) const WARN_INTERVAL: Duration = Duration::from_secs(30);

const DESTS: [&str; 4] = ["local", "node", "user", "topic"];
const DROP_REASONS: [&str; 6] = [
    "busy",
    "drop_oldest",
    "no_route",
    "rejected",
    "panic",
    "session_closed",
];
const ASK_REASONS: [&str; 6] = [
    "busy",
    "closed",
    "peer_dead",
    "no_route",
    "too_large",
    "overloaded",
];
const WARN_SLOTS: usize = 64;
const WARN_INTERVAL_MS: u64 = 5_000;

/// 入站帧在 handler 之前或之中被丢弃的原因；`Rejected` 是 handler 自己的拒绝，`SessionClosed` 是 session 关闭时滞留在入站队列而未执行的帧，其余是容量、路由与 panic。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum InboundDrop {
    Busy,
    DropOldest,
    NoRoute,
    Rejected,
    Panic,
    SessionClosed,
}

impl InboundDrop {
    pub(crate) fn from_reject(reject: Reject) -> Self {
        match reject {
            Reject::Busy => Self::Busy,
            Reject::NoRoute => Self::NoRoute,
            _ => Self::Rejected,
        }
    }
}
const REASONS: [&str; 6] = [
    "busy",
    "closed",
    "peer_dead",
    "no_route",
    "too_large",
    "encode",
];

pub struct Metrics {
    pub(crate) tell_ok: AtomicU64,
    pub(crate) tell_busy: AtomicU64,
    pub(crate) tell_reject: AtomicU64,
    pub(crate) ask_ok: AtomicU64,
    pub(crate) ask_timeout: AtomicU64,
    pub(crate) ask_in_flight: AtomicU64,
    pub(crate) remote_ask_in_flight: AtomicU64,
    pub(crate) ask_cancel_sends: AtomicU64,
    pub(crate) ask_cancel_receives: AtomicU64,
    pub(crate) ask_cancel_unknown: AtomicU64,
    pub(crate) ask_cancel_queue_reject: AtomicU64,
    pub(crate) ask_cancel_tombstone_evictions: AtomicU64,
    pub(crate) ack_in_flight: AtomicU64,
    /// ask 表满而被拒绝的 ask 数：in_flight gauge 停在上限时只有它能说明拒绝了多少。
    pub(crate) ask_table_full: AtomicU64,
    pub(crate) ack_table_full: AtomicU64,
    /// 单个 peer 用满 ask 份额而被拒绝的 ask 数，与全表满区分：慢 owner 只会触发这一个。
    pub(crate) ask_peer_quota_full: AtomicU64,
    pub(crate) ack_peer_quota_full: AtomicU64,
    pub(crate) sessions: AtomicU64,
    pub(crate) live_nodes: AtomicU64,
    pub(crate) connections: AtomicU64,
    pub(crate) topic_partial_busy: AtomicU64,
    pub(crate) handshake_reject: AtomicU64,
    pub(crate) auth_reject: AtomicU64,
    pub(crate) gossip_auth_reject: AtomicU64,
    pub(crate) keys: KeyMetrics,
    pub(crate) foreign_settle: AtomicU64,
    foreign_settle_warnings: Mutex<WindowState>,
    pub(crate) placement_quorum_undersized: AtomicU64,
    /// membership 里 `PLACEMENT_PROBE_TTL` 内没有探针到达的对端数。
    pub(crate) placement_silent_peers: AtomicU64,
    /// 被 quorum 报告为静默而退出放置候选集的成员数（可能含本机）。
    pub(crate) placement_excluded_peers: AtomicU64,
    /// 本进程见过的活节点数高水位。分区后当前值会缩小，undersized 判据必须用它，否则少数派一侧的告警恰好在最危险的时刻归零。
    pub(crate) peak_live_nodes: AtomicU64,
    /// 活节点数越过 `MAX_NODES`：放置面 fail-closed，但连接面仍然接客。
    pub(crate) over_capacity: AtomicU64,
    /// mesh 主动 dial 失败次数：黑洞或不可达的 peer 只有这个计数器可见。
    pub(crate) dial_failures: AtomicU64,
    /// seed 解析失败、超时或解析为空的次数：孤立节点定位 DNS 问题只有这个计数器可见。
    pub(crate) seed_resolve_failures: AtomicU64,
    /// 入站握手 I/O 失败或 2 秒超时的次数，PSK 拒绝另计 `auth_reject`，接纳确认被拒另计 `accept_peer_reject`。
    pub(crate) accept_handshake_failures: AtomicU64,
    /// 入站握手成功但接纳条件不成立的次数：本机拒绝对端（不在当前 membership、代数过期、本机停机、重复会话或容量已满），或发起方在接纳确认里拒绝了本机。
    pub(crate) accept_peer_reject: AtomicU64,
    /// 入站或出站握手与本集群 gossip datagram 因对端 Hello 版本不同而被拒的次数：滚动升级跨越 wire 变更时的唯一信号。
    pub(crate) hello_version_mismatch: AtomicU64,
    /// 已并入 `hello_version_mismatch` 的 gossip 版本不一致累计数，membership 快照按差值累加。
    pub(crate) gossip_version_mismatch_seen: AtomicU64,
    /// 每次成员刷新里集群一致键摘要与本机不同的对端数之和，不一致持续期间持续上涨。
    pub(crate) cluster_consistent_mismatch: AtomicU64,
    /// cluster listener accept 失败次数（EMFILE 等），每次失败后退避 1 秒。
    pub(crate) accept_error: AtomicU64,
    /// 长时间收不到放置探针而被主动拆掉的 session 数：静默黑洞的唯一信号。
    pub(crate) silent_session_reaps: AtomicU64,
    /// 本机 mesh tick 间隔超过 `PLACEMENT_PROBE_TTL` 的次数：对端把本机报成静默时，据此区分本机阻塞与链路故障。
    pub(crate) mesh_tick_stall: AtomicU64,
    /// `Dest::User` 没有 canonical route 时退化成向全部活成员扇出的次数。
    pub(crate) user_convergence_fanout: AtomicU64,
    /// 同一 uid 在窗口内超出扇出次数上限而被短路成 NoRoute 的推送数。
    pub(crate) user_convergence_suppressions: AtomicU64,
    /// acked 收敛扇出在途数已满而被拒绝的推送数。
    pub(crate) user_convergence_acked_full: AtomicU64,
    pub(crate) task_reject: AtomicU64,
    pub(crate) task_failure: AtomicU64,
    pub(crate) wire_shape_mismatch_peers: AtomicU64,
    tell_ok_by_dest: [AtomicU64; 4],
    tell_busy_by_dest: [AtomicU64; 4],
    tell_reject_by_reason: [AtomicU64; REASONS.len()],
    session_closed_by_reason: [AtomicU64; CloseReason::ALL.len()],
    inbound_drop_by_reason: [AtomicU64; DROP_REASONS.len()],
    ask_reject_by_reason: [AtomicU64; ASK_REASONS.len()],
    started: Instant,
    tell_warn_at: [AtomicU64; WARN_SLOTS],
}

impl Default for Metrics {
    fn default() -> Self {
        Self {
            tell_ok: AtomicU64::new(0),
            tell_busy: AtomicU64::new(0),
            tell_reject: AtomicU64::new(0),
            ask_ok: AtomicU64::new(0),
            ask_timeout: AtomicU64::new(0),
            ask_in_flight: AtomicU64::new(0),
            remote_ask_in_flight: AtomicU64::new(0),
            ask_cancel_sends: AtomicU64::new(0),
            ask_cancel_receives: AtomicU64::new(0),
            ask_cancel_unknown: AtomicU64::new(0),
            ask_cancel_queue_reject: AtomicU64::new(0),
            ask_cancel_tombstone_evictions: AtomicU64::new(0),
            ack_in_flight: AtomicU64::new(0),
            ask_table_full: AtomicU64::new(0),
            ack_table_full: AtomicU64::new(0),
            ask_peer_quota_full: AtomicU64::new(0),
            ack_peer_quota_full: AtomicU64::new(0),
            sessions: AtomicU64::new(0),
            live_nodes: AtomicU64::new(1),
            connections: AtomicU64::new(0),
            topic_partial_busy: AtomicU64::new(0),
            handshake_reject: AtomicU64::new(0),
            auth_reject: AtomicU64::new(0),
            gossip_auth_reject: AtomicU64::new(0),
            keys: KeyMetrics::default(),
            foreign_settle: AtomicU64::new(0),
            foreign_settle_warnings: Mutex::new(WindowState::default()),
            placement_quorum_undersized: AtomicU64::new(0),
            placement_silent_peers: AtomicU64::new(0),
            placement_excluded_peers: AtomicU64::new(0),
            peak_live_nodes: AtomicU64::new(1),
            over_capacity: AtomicU64::new(0),
            dial_failures: AtomicU64::new(0),
            seed_resolve_failures: AtomicU64::new(0),
            accept_handshake_failures: AtomicU64::new(0),
            accept_peer_reject: AtomicU64::new(0),
            hello_version_mismatch: AtomicU64::new(0),
            gossip_version_mismatch_seen: AtomicU64::new(0),
            cluster_consistent_mismatch: AtomicU64::new(0),
            accept_error: AtomicU64::new(0),
            silent_session_reaps: AtomicU64::new(0),
            mesh_tick_stall: AtomicU64::new(0),
            user_convergence_fanout: AtomicU64::new(0),
            user_convergence_suppressions: AtomicU64::new(0),
            user_convergence_acked_full: AtomicU64::new(0),
            task_reject: AtomicU64::new(0),
            task_failure: AtomicU64::new(0),
            wire_shape_mismatch_peers: AtomicU64::new(0),
            tell_ok_by_dest: std::array::from_fn(|_| AtomicU64::new(0)),
            tell_busy_by_dest: std::array::from_fn(|_| AtomicU64::new(0)),
            tell_reject_by_reason: std::array::from_fn(|_| AtomicU64::new(0)),
            session_closed_by_reason: std::array::from_fn(|_| AtomicU64::new(0)),
            inbound_drop_by_reason: std::array::from_fn(|_| AtomicU64::new(0)),
            ask_reject_by_reason: std::array::from_fn(|_| AtomicU64::new(0)),
            started: Instant::now(),
            tell_warn_at: std::array::from_fn(|_| AtomicU64::new(0)),
        }
    }
}

impl Metrics {
    pub fn tell_ok_total(&self) -> u64 {
        self.tell_ok.load(Ordering::Relaxed)
    }

    /// 握手与 gossip 两层因 `HELLO_VERSION` 不同被拒的累计数，facade readiness 按增量判断混版本滚动。
    pub fn hello_version_mismatch_total(&self) -> u64 {
        self.hello_version_mismatch.load(Ordering::Relaxed)
    }

    pub fn topic_partial_busy_total(&self) -> u64 {
        self.topic_partial_busy.load(Ordering::Relaxed)
    }

    /// facade 的本地加远端 topic 组合投递在 Fabric 之外判定部分失败，计数口径与 `tell_topic` 一致。
    pub fn record_topic_partial_busy(&self) {
        self.topic_partial_busy.fetch_add(1, Ordering::Relaxed);
    }

    pub(crate) fn record_tell_ok(&self, dest: &Dest) {
        self.tell_ok.fetch_add(1, Ordering::Relaxed);
        self.tell_ok_by_dest[dest_index(dest)].fetch_add(1, Ordering::Relaxed);
    }

    pub(crate) fn record_tell_busy(&self, dest: &Dest) {
        self.tell_busy.fetch_add(1, Ordering::Relaxed);
        self.tell_busy_by_dest[dest_index(dest)].fetch_add(1, Ordering::Relaxed);
        self.record_reject(Reject::Busy);
    }

    pub(crate) fn record_reject(&self, reject: Reject) {
        self.tell_reject.fetch_add(1, Ordering::Relaxed);
        self.tell_reject_by_reason[reject_index(reject)].fetch_add(1, Ordering::Relaxed);
    }

    pub(crate) fn record_inbound_drop(&self, reason: InboundDrop) {
        self.inbound_drop_by_reason[reason as usize].fetch_add(1, Ordering::Relaxed);
    }

    #[cfg(test)]
    pub(crate) fn inbound_drop_count(&self, reason: InboundDrop) -> u64 {
        self.inbound_drop_by_reason[reason as usize].load(Ordering::Acquire)
    }

    #[cfg(test)]
    pub(crate) fn inbound_drop_total(&self) -> u64 {
        self.inbound_drop_by_reason
            .iter()
            .map(|count| count.load(Ordering::Acquire))
            .sum()
    }

    /// 只统计请求被拒或应答超限的结局，Timeout、Handler 与 Interrupted 不属于拒绝。
    pub(crate) fn record_ask_reject(&self, error: &AskError) {
        if let Some(index) = ask_reject_index(error) {
            self.ask_reject_by_reason[index].fetch_add(1, Ordering::Relaxed);
        }
    }

    #[cfg(test)]
    pub(crate) fn ask_reject_count(&self, error: &AskError) -> u64 {
        ask_reject_index(error).map_or(0, |index| {
            self.ask_reject_by_reason[index].load(Ordering::Acquire)
        })
    }

    /// 同一 kind 的 handler 拒绝与 panic 日志按固定间隔放行一条；kind 按槽位取模共享，冲突只会更保守。
    pub(crate) fn warn_permit(&self, kind: u16) -> bool {
        self.warn_permit_at(kind, self.started.elapsed().as_millis() as u64 + 1)
    }

    /// 先取时刻再读槽位，并发调用者可能已写入更晚的时刻，差值必须饱和。
    fn warn_permit_at(&self, kind: u16, now: u64) -> bool {
        let slot = &self.tell_warn_at[kind as usize % WARN_SLOTS];
        let last = slot.load(Ordering::Relaxed);
        if last != 0 && now.saturating_sub(last) < WARN_INTERVAL_MS {
            return false;
        }
        slot.compare_exchange(last, now, Ordering::Relaxed, Ordering::Relaxed)
            .is_ok()
    }

    pub(crate) fn record_session_close(&self, reason: CloseReason) {
        self.session_closed_by_reason[reason as usize].fetch_add(1, Ordering::Relaxed);
    }

    /// 每条 session 各持一个远端 ask 表，进程级 gauge 只能按登记与移除增减。
    pub(crate) fn remote_ask_started(&self) {
        self.remote_ask_in_flight.fetch_add(1, Ordering::Relaxed);
    }

    pub(crate) fn remote_ask_finished(&self) {
        self.remote_ask_in_flight.fetch_sub(1, Ordering::Relaxed);
    }

    /// 每次丢弃都计数；warn 全进程共用一个窗口。
    pub(crate) fn record_foreign_settle(&self, now: Instant) -> Option<u64> {
        self.foreign_settle.fetch_add(1, Ordering::Relaxed);
        self.foreign_settle_warnings
            .lock()
            .admit(WARN_INTERVAL, now)
    }
}

mod keys;
mod render;

use keys::KeyMetrics;

fn dest_index(dest: &Dest) -> usize {
    match dest {
        Dest::Local => 0,
        Dest::Node(_) => 1,
        Dest::User(_) => 2,
        Dest::Topic(_) => 3,
    }
}

fn ask_reject_index(error: &AskError) -> Option<usize> {
    match error {
        AskError::Busy => Some(0),
        AskError::Closed => Some(1),
        AskError::PeerDead => Some(2),
        AskError::NoRoute => Some(3),
        AskError::TooLarge => Some(4),
        AskError::Overloaded => Some(5),
        AskError::Timeout | AskError::Handler(_) | AskError::Interrupted => None,
    }
}

fn reject_index(reject: Reject) -> usize {
    match reject {
        Reject::Busy => 0,
        Reject::Closed => 1,
        Reject::PeerDead => 2,
        Reject::NoRoute => 3,
        Reject::TooLarge => 4,
        Reject::Encode => 5,
        _ => 1,
    }
}

#[cfg(test)]
mod tests;
