use crate::session::CloseReason;
use crate::types::{Dest, Reject};
use std::sync::atomic::{AtomicU64, Ordering};

const DESTS: [&str; 4] = ["local", "node", "user", "topic"];
const REASONS: [&str; 6] = [
    "busy",
    "closed",
    "peer_dead",
    "no_route",
    "too_large",
    "encode",
];

pub struct Metrics {
    pub tell_ok: AtomicU64,
    pub tell_busy: AtomicU64,
    pub tell_reject: AtomicU64,
    pub ask_ok: AtomicU64,
    pub ask_timeout: AtomicU64,
    pub ask_inflight: AtomicU64,
    pub remote_ask_inflight: AtomicU64,
    pub ask_cancel_sent: AtomicU64,
    pub ask_cancel_received: AtomicU64,
    pub ask_cancel_unknown: AtomicU64,
    pub ask_cancel_queue_reject: AtomicU64,
    pub ask_cancel_tombstone_evicted: AtomicU64,
    pub ack_inflight: AtomicU64,
    /// ask 表满而被拒绝的 ask 数：inflight gauge 停在上限时只有它能说明拒绝了多少。
    pub ask_table_full: AtomicU64,
    pub ack_table_full: AtomicU64,
    pub inbound_drop: AtomicU64,
    pub sessions: AtomicU64,
    pub live_nodes: AtomicU64,
    pub connections: AtomicU64,
    pub topic_partial_busy: AtomicU64,
    pub handshake_reject: AtomicU64,
    pub auth_reject: AtomicU64,
    pub gossip_auth_reject: AtomicU64,
    pub foreign_settle: AtomicU64,
    pub placement_quorum_undersized: AtomicU64,
    /// membership 里 `PLACEMENT_PROBE_TTL` 内没有探针到达的对端数。
    pub placement_silent_peers: AtomicU64,
    /// 被 quorum 报告为静默而退出放置候选集的成员数（可能含本机）。
    pub placement_excluded_peers: AtomicU64,
    /// 本进程见过的活节点数高水位。分区后当前值会缩小，undersized 判据必须用它，
    /// 否则少数派一侧的告警恰好在最危险的时刻归零。
    pub peak_live_nodes: AtomicU64,
    /// 活节点数越过 `MAX_NODES`：放置面 fail-closed，但连接面仍然接客。
    pub over_capacity: AtomicU64,
    /// mesh 主动 dial 失败次数：黑洞或不可达的 peer 只有这个计数器可见。
    pub dial_failed: AtomicU64,
    /// 入站握手 I/O 失败或 2 秒超时的次数，PSK 拒绝另计 `auth_reject`。
    pub accept_handshake_failed: AtomicU64,
    /// cluster listener accept 失败次数（EMFILE 等），每次失败后退避 1 秒。
    pub accept_error: AtomicU64,
    /// 长时间收不到放置探针而被主动拆掉的 session 数：静默黑洞的唯一信号。
    pub silent_session_reaped: AtomicU64,
    /// `Dest::User` 没有 canonical route 时退化成向全部活成员扇出的次数。
    pub user_convergence_fanout: AtomicU64,
    pub task_reject: AtomicU64,
    pub task_failure: AtomicU64,
    tell_ok_by_dest: [AtomicU64; 4],
    tell_busy_by_dest: [AtomicU64; 4],
    tell_reject_by_reason: [AtomicU64; REASONS.len()],
    session_closed_by_reason: [AtomicU64; CloseReason::ALL.len()],
}

impl Default for Metrics {
    fn default() -> Self {
        Self {
            tell_ok: AtomicU64::new(0),
            tell_busy: AtomicU64::new(0),
            tell_reject: AtomicU64::new(0),
            ask_ok: AtomicU64::new(0),
            ask_timeout: AtomicU64::new(0),
            ask_inflight: AtomicU64::new(0),
            remote_ask_inflight: AtomicU64::new(0),
            ask_cancel_sent: AtomicU64::new(0),
            ask_cancel_received: AtomicU64::new(0),
            ask_cancel_unknown: AtomicU64::new(0),
            ask_cancel_queue_reject: AtomicU64::new(0),
            ask_cancel_tombstone_evicted: AtomicU64::new(0),
            ack_inflight: AtomicU64::new(0),
            ask_table_full: AtomicU64::new(0),
            ack_table_full: AtomicU64::new(0),
            inbound_drop: AtomicU64::new(0),
            sessions: AtomicU64::new(0),
            live_nodes: AtomicU64::new(1),
            connections: AtomicU64::new(0),
            topic_partial_busy: AtomicU64::new(0),
            handshake_reject: AtomicU64::new(0),
            auth_reject: AtomicU64::new(0),
            gossip_auth_reject: AtomicU64::new(0),
            foreign_settle: AtomicU64::new(0),
            placement_quorum_undersized: AtomicU64::new(0),
            placement_silent_peers: AtomicU64::new(0),
            placement_excluded_peers: AtomicU64::new(0),
            peak_live_nodes: AtomicU64::new(1),
            over_capacity: AtomicU64::new(0),
            dial_failed: AtomicU64::new(0),
            accept_handshake_failed: AtomicU64::new(0),
            accept_error: AtomicU64::new(0),
            silent_session_reaped: AtomicU64::new(0),
            user_convergence_fanout: AtomicU64::new(0),
            task_reject: AtomicU64::new(0),
            task_failure: AtomicU64::new(0),
            tell_ok_by_dest: std::array::from_fn(|_| AtomicU64::new(0)),
            tell_busy_by_dest: std::array::from_fn(|_| AtomicU64::new(0)),
            tell_reject_by_reason: std::array::from_fn(|_| AtomicU64::new(0)),
            session_closed_by_reason: std::array::from_fn(|_| AtomicU64::new(0)),
        }
    }
}

impl Metrics {
    pub fn record_tell_ok(&self, dest: &Dest) {
        self.tell_ok.fetch_add(1, Ordering::Relaxed);
        self.tell_ok_by_dest[dest_index(dest)].fetch_add(1, Ordering::Relaxed);
    }

    pub fn record_tell_busy(&self, dest: &Dest) {
        self.tell_busy.fetch_add(1, Ordering::Relaxed);
        self.tell_busy_by_dest[dest_index(dest)].fetch_add(1, Ordering::Relaxed);
        self.record_reject(Reject::Busy);
    }

    pub fn record_reject(&self, reject: Reject) {
        self.tell_reject.fetch_add(1, Ordering::Relaxed);
        self.tell_reject_by_reason[reject_index(reject)].fetch_add(1, Ordering::Relaxed);
    }

    pub(crate) fn record_session_closed(&self, reason: CloseReason) {
        self.session_closed_by_reason[reason as usize].fetch_add(1, Ordering::Relaxed);
    }

    pub fn set_ask_inflight(&self, value: usize) {
        self.ask_inflight.store(value as u64, Ordering::Relaxed);
    }

    pub fn set_ack_inflight(&self, value: usize) {
        self.ack_inflight.store(value as u64, Ordering::Relaxed);
    }

    /// 每条 session 各持一个远端 ask 表，进程级 gauge 只能按登记与移除增减。
    pub(crate) fn remote_ask_started(&self) {
        self.remote_ask_inflight.fetch_add(1, Ordering::Relaxed);
    }

    pub(crate) fn remote_ask_finished(&self) {
        self.remote_ask_inflight.fetch_sub(1, Ordering::Relaxed);
    }
}

mod render;

fn dest_index(dest: &Dest) -> usize {
    match dest {
        Dest::Local => 0,
        Dest::Node(_) => 1,
        Dest::User(_) => 2,
        Dest::Topic(_) => 3,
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
    }
}
