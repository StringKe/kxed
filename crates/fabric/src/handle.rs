use crate::ask_table::{AckTable, AskOwner, AskTable};
use crate::auth::HandshakeRole;
use crate::budget::{Budgeted, ByteBudget};
use crate::codec::{
    encode_wire, encoded_envelope_len, encoded_envelope_parts_len, validate_envelope, Frame,
};
use crate::config::{ConfigError, FabricConfig};
use crate::inbound::{InboundLease, InboundTracker};
use crate::membership::{LivePeer, LivePeerSnapshot, Membership};
use crate::metrics::Metrics;
use crate::session::{
    exchange_hello, PeerHello, PresenceTable, Session, SessionCloseHook, SessionDepartureHook,
    SessionFailureHook,
};
use crate::types::{
    is_presence_control_kind, is_task_transport_kind, AckErr, AskErr, AskHandlerError, Dest,
    Envelope, EnvelopeParts, InboundMode, MailboxHandler, NodeCapabilities, NodeId, Reject,
    ReplyParts, TopicId, Uid, ASK_SLOTS, FABRIC_TASK_SLOTS, HANDLER_PANIC_PAYLOAD, HANDSHAKE_SLOTS,
    KIND_BROADCAST, KIND_BROADCAST_EVENT, KIND_CONNECTION_EVENT, KIND_CONNECTION_PUSH,
    KIND_CRON_SEEN, KIND_JOB_DELAY_CANCEL, KIND_JOB_DELAY_SCHEDULE, KIND_JOB_STEAL,
    KIND_PLACEMENT_VIEW, KIND_PLUGIN_SESSION, KIND_RESIDENT_CALL, KIND_RESIDENT_NOTIFY,
    KIND_RESIDENT_RELEASE, KIND_TASK_CHILD_ADMIT, KIND_TASK_CRON_ADMIT,
    KIND_TASK_CRON_SEEN_HANDOFF, KIND_TASK_EXECUTE, KIND_TASK_ROOT_ADMIT, KIND_TASK_SETTLE,
    KIND_TASK_TIMER_HANDOFF, LOCAL_MAILBOX_BYTES, MAX_NODES, MAX_PAYLOAD, TASK_FAILURE_MESSAGES,
    TASK_FAILURE_MESSAGE_BYTES,
};
use crate::TaskAdmissionGates;
use arc_swap::ArcSwap;
use bytes::Bytes;
use flume::{bounded, Receiver, Sender, TrySendError};
use futures_util::{stream::FuturesUnordered, FutureExt, StreamExt};
use parking_lot::Mutex;
use std::collections::{HashMap, HashSet, VecDeque};
use std::future::Future;
use std::net::SocketAddr;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicU8, Ordering};
use std::sync::{Arc, OnceLock, Weak};
use std::time::{Duration, Instant};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{watch, Mutex as TokioMutex, Notify, Semaphore};
use tokio::task::JoinHandle;

type LocalPushFn = Arc<dyn Fn(&Uid, u16, u128, Bytes) -> Result<(), Reject> + Send + Sync>;
type AcceptingCheck = Arc<dyn Fn() -> bool + Send + Sync>;

enum LocalMsg {
    Tell(EnvelopeParts, InboundLease),
    Ask(EnvelopeParts, InboundLease),
}

struct OwnedTask {
    task: Option<JoinHandle<()>>,
}

impl OwnedTask {
    fn new(task: JoinHandle<()>) -> Self {
        Self { task: Some(task) }
    }

    fn is_finished(&self) -> bool {
        self.task.as_ref().is_none_or(JoinHandle::is_finished)
    }

    fn abort(&self) {
        if let Some(task) = &self.task {
            task.abort();
        }
    }

    async fn join(mut self) {
        if let Some(task) = self.task.take() {
            let _ = task.await;
        }
    }
}

impl Drop for OwnedTask {
    fn drop(&mut self) {
        if let Some(task) = self.task.take() {
            task.abort();
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum TaskKind {
    Service,
    Work,
}

struct OwnedSessions {
    sessions: Vec<Arc<Session>>,
}

impl Drop for OwnedSessions {
    fn drop(&mut self) {
        for session in &self.sessions {
            session.abort();
        }
    }
}

struct FabricShutdownGuard<'a> {
    inner: &'a Inner,
    armed: bool,
}

impl Drop for FabricShutdownGuard<'_> {
    fn drop(&mut self) {
        if self.armed {
            emergency_stop_inner(self.inner);
        }
    }
}

struct Inner {
    local_id: NodeId,
    generation: u64,
    capabilities: NodeCapabilities,
    task_gates: AtomicU8,
    /// Resident 放置候选资格位，独立于 capability bit：滚动升级期间
    /// 旧进程不发这个 kv，握手与 membership 解析都不能因它失败而拒绝整条 peer。
    resident_hosting: AtomicBool,
    /// 启动配置里 `fabric.seeds` 是否非空，决定候选集是否需要跨进程视图。
    clustered: bool,
    /// 运行期是否曾在 membership 投影里观察到远端成员。seeds 为空却被别人当
    /// seed 的进程也必须按集群处理，所以这个位一旦置上就不再回落。
    observed_peers: AtomicBool,
    /// `fabric.placement.quorum` 是否已经无法保证唯一 owner（不大于活节点数的一半）。
    quorum_undersized: AtomicBool,
    /// 本进程见过的活节点数高水位。undersized 判据必须用它而不是当前 tick 的值，
    /// 否则分区后少数派一侧的规模缩小，告警反而在最危险的时刻消失。
    peak_observed_nodes: AtomicU64,
    /// undersized 连续成立的起点。滚动扩容与冷启动会正常经过 undersized，
    /// 只有持续超过 grace 才是配置真的错了，这时放置面才 fail-closed。
    undersized_since: Mutex<Option<tokio::time::Instant>>,
    /// `fabric.placement.quorum`：放置视图一致性所需的成员数（含本机）。
    placement_quorum: usize,
    /// `fabric.node_id` 与 `fabric.generation` 是否由配置显式给定。
    explicit_identity: bool,
    /// 稳态下每隔多少个 mesh tick 做一次定向 gossip，由 detector 配置换算。
    gossip_ticks: u64,
    /// 被替换的 session 允许 drain 多久后强制回收，来自 `fabric.session.retire_deadline_ms`。
    retire_deadline: Duration,
    accepting: AcceptingCheck,
    handler: Arc<dyn MailboxHandler>,
    local_tx: Sender<Budgeted<LocalMsg>>,
    local_budget: ByteBudget,
    next_id: AtomicU64,
    asks: Arc<AskTable>,
    acks: Arc<AckTable>,
    ask_handlers: Arc<Semaphore>,
    handshakes: Arc<Semaphore>,
    inbound: InboundTracker,
    sessions: Mutex<HashMap<NodeId, Arc<Session>>>,
    retired_sessions: Mutex<Vec<Arc<Session>>>,
    /// 宣告过 Departing 的对端与它当时的 generation。session 关闭后这条记录
    /// 还要活着：清理帧的重试判据不能随连接一起消失。
    departed_peers: Mutex<HashMap<NodeId, u64>>,
    members: ArcSwap<MembershipProjection>,
    routing_update: Mutex<()>,
    remote_task_route: TaskRouteCache,
    next_session_route: AtomicU64,
    presence: PresenceTable,
    /// 经 mesh TCP session 证实过的对端放置视图指纹与本机观察时刻。
    placement_probes: Arc<PlacementProbes>,
    metrics: Arc<Metrics>,
    queue_depth: AtomicU32,
    connection_count: AtomicU64,
    auth_key: Option<crate::auth::AuthKey>,
    closed: AtomicBool,
    shutdown_done: AtomicBool,
    over_capacity: AtomicBool,
    shutdown_lock: TokioMutex<()>,
    task_failed: AtomicBool,
    task_failure_count: AtomicU64,
    task_failures: Mutex<Vec<String>>,
    close_notify: Notify,
    membership: Mutex<Option<Arc<Membership>>>,
    membership_epoch: AtomicU64,
    membership_epoch_tx: Mutex<Option<watch::Sender<u64>>>,
    listener: Mutex<Option<SocketAddr>>,
    gossip_addr: Mutex<Option<SocketAddr>>,
    local_push: OnceLock<LocalPushFn>,
    dialing: Mutex<HashSet<NodeId>>,
    #[cfg(test)]
    accepted_connections: AtomicU64,
    #[cfg(test)]
    dial_attempts: AtomicU64,
    next_task: AtomicU64,
    tasks: Mutex<HashMap<u64, OwnedTask>>,
}

struct FabricOwner {
    inner: Weak<Inner>,
}

impl Drop for FabricOwner {
    fn drop(&mut self) {
        if let Some(inner) = self.inner.upgrade() {
            emergency_stop_inner(&inner);
        }
    }
}

#[derive(Clone)]
pub struct FabricHandle {
    inner: Arc<Inner>,
    _owner: Option<Arc<FabricOwner>>,
}

impl FabricHandle {
    fn detached(&self) -> Self {
        Self {
            inner: self.inner.clone(),
            _owner: None,
        }
    }
}

/// 接收侧必须重复发送侧的整套 kind policy：链路上没有完整性保护，注入一条
/// 本机没有对应 capability 的 kind 时传输层要自己挡掉，不能只靠上层 NoRoute。
fn session_accepting(inner: &Arc<Inner>) -> Arc<dyn Fn(u16) -> bool + Send + Sync> {
    let inner_capabilities = inner.capabilities;
    let inner = Arc::downgrade(inner);
    Arc::new(move |kind| {
        inner.upgrade().is_some_and(|inner| {
            let handle = FabricHandle {
                inner,
                _owner: None,
            };
            capabilities_allow_kind(inner_capabilities, kind)
                && kind_is_accepted(handle.is_accepting(), handle.task_admission_gates(), kind)
        })
    })
}

mod accept;
mod ask_delivery;
mod bootstrap;
mod direct;
mod kind_policy;
mod membership_projection;
mod mesh;
mod node_delivery;
mod placement_api;
mod placement_probe;
mod public_api;
mod results;
mod routing;
mod seed;
mod shutdown;
mod status;
mod tasks;
mod user_delivery;

pub use direct::{tcp_pair, CountingHandler, EchoHandler};
pub use placement_api::{DegradedReason, PlacementAgreement, ResidentHosts};
pub use placement_probe::{PLACEMENT_PROBE_INTERVAL, PLACEMENT_PROBE_TTL};

use accept::accept_loop;
use bootstrap::boot_inner;
use kind_policy::{capabilities_allow_kind, kind_is_accepted, required_capability};
use membership_projection::{allowed_peers, peer_is_current_and_allowed, MembershipProjection};
use mesh::{gossip_ticks, install_session, mesh_loop};
use placement_probe::{PlacementProbeHandler, PlacementProbes};
use results::{
    emergency_stop_inner, AckSummary, NodeTargets, RejectSummary, SessionTarget, SessionTargets,
};
use routing::{best_remote_task, session_close_hook, TaskRouteCache};
use seed::{seed_refresh_loop, system_seed_lookup};
use shutdown::session_departure_hook;
use tasks::{
    advertised_with_actual_port, busy_ratio_monitor, deadline_wheel, drain_tasks, local_hello,
    local_worker, register_required_task, register_task, reserve_gossip_addr, retire_session,
    session_failure_hook,
};

#[cfg(test)]
use bootstrap::boot_inner_with_seed_lookup;
#[cfg(test)]
use direct::{install_direct_session, wait_credit};
#[cfg(test)]
use mesh::{dial_peer, next_gossip_peer, update_members};
#[cfg(test)]
use placement_api::QUORUM_UNDERSIZED_GRACE;
#[cfg(test)]
use placement_probe::PLACEMENT_PROBE_SILENCE;
#[cfg(test)]
use tasks::busy_ratio_exceeds_threshold;

#[cfg(test)]
mod tests {
    use super::*;

    include!("handle/tests/support.rs");
    include!("handle/tests/boot_validation.rs");
    include!("handle/tests/lifecycle.rs");
    include!("handle/tests/membership.rs");
    include!("handle/tests/mesh_contract.rs");
    include!("handle/tests/departure.rs");
    include!("handle/tests/user_routing.rs");
    include!("handle/tests/topic_fanout.rs");
    include!("handle/tests/user_convergence.rs");
    include!("handle/tests/network.rs");
    include!("handle/tests/ask_cancel.rs");
    include!("handle/tests/task_transport.rs");
    include!("handle/tests/placement.rs");
    include!("handle/tests/quorum.rs");
    include!("handle/tests/interrupted.rs");
    include!("handle/tests/settlement.rs");
    include!("handle/tests/psk_cluster.rs");
}
