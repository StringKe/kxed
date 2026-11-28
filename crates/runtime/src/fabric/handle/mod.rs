use crate::fabric::ask_table::{AckTable, AskTable};
use crate::fabric::budget::{Budgeted, LeaseBudget};
use crate::fabric::inbound::{InboundLease, InboundTracker};
use crate::fabric::membership::MembershipBackend;
use crate::fabric::metrics::Metrics;
use crate::fabric::session::{PeerSession, PresenceTable};
use crate::fabric::types::{
    EnvelopeParts, MailboxHandler, NodeId, ProcessCapabilities, Reject, Uid,
};
use crate::fabric::wire_shape::WireShapes;
use arc_swap::ArcSwap;
use bytes::Bytes;
use flume::Sender;
use parking_lot::Mutex;
use peak::PeakLiveNodes;
use std::collections::{HashMap, HashSet};
use std::net::SocketAddr;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicU8};
use std::sync::{Arc, OnceLock, Weak};
use std::time::Duration;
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
    sessions: Vec<Arc<PeerSession>>,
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
    cluster_id: String,
    discovery_mode: crate::fabric::config::FabricDiscoveryMode,
    membership_backend: crate::fabric::config::FabricMembershipBackend,
    capabilities: ProcessCapabilities,
    task_gates: AtomicU8,
    /// Resident 放置候选资格位，独立于 capability bit：对端未发布该 kv 时握手与成员解析仍正常保留该节点。
    resident_hosting: AtomicBool,
    /// 启动配置里 `fabric.seeds` 是否非空，决定候选集是否需要跨进程视图。
    clustered: bool,
    /// 运行期是否曾在 membership 投影里观察到远端成员；未配 `seeds` 但被其他节点作为 seed 接入时置位且单向锁存。
    observed_peers: AtomicBool,
    /// `fabric.placement.quorum` 是否已经无法保证唯一 owner（不大于活节点数的一半）。
    quorum_undersized: AtomicBool,
    /// 本进程见过的活节点数高水位。undersized 判据必须用它而不是当前 tick 的值，否则分区后少数派一侧的规模缩小，告警反而在最危险的时刻消失。
    peak: PeakLiveNodes,
    /// `fabric.placement.quorum`：放置视图一致性所需的成员数（含本机）。
    placement_quorum: usize,
    /// `fabric.node_id` 与 `fabric.generation` 是否由配置显式给定。
    explicit_identity: bool,
    /// 稳态下每隔多少个 mesh tick 做一次定向 gossip，由 detector 配置换算。
    gossip_ticks: u64,
    /// 被替换的 session 允许 drain 多久后强制回收，来自 `fabric.session.retire_timeout`。
    retire_timeout: Duration,
    accepting: AcceptingCheck,
    /// 新 dispatch 与新 Task 执行的接纳位，drain 一开始就关；accepting 要到 drain 结束才关，两者分开是因为 drain 期间本机仍是 Resident 放置成员与已接纳工作的执行者。
    work_intake: OnceLock<AcceptingCheck>,
    handler: Arc<dyn MailboxHandler>,
    local_tx: Sender<Budgeted<LocalMsg>>,
    local_budget: LeaseBudget,
    next_id: AtomicU64,
    asks: Arc<AskTable>,
    acks: Arc<AckTable>,
    ask_handlers: Arc<Semaphore>,
    local_ask_tasks: crate::fabric::executor::AskExecutor,
    handshakes: Arc<Semaphore>,
    inbound: InboundTracker,
    sessions: Mutex<HashMap<NodeId, Arc<PeerSession>>>,
    retired_sessions: Mutex<Vec<Arc<PeerSession>>>,
    /// 宣告过 Departing 的对端与它当时的 generation。session 关闭后这条记录还要活着：清理帧的重试判据不能随连接一起消失。
    departed_peers: Mutex<HashMap<NodeId, u64>>,
    members: ArcSwap<MembershipProjection>,
    routing_update: Mutex<()>,
    next_session_route: AtomicU64,
    presence: PresenceTable,
    /// 经 mesh TCP session 证实过的对端放置视图指纹与本机观察时刻。
    placement_probes: Arc<PlacementProbes>,
    metrics: Arc<Metrics>,
    queue_depth: AtomicU32,
    connection_count: AtomicU64,
    fabric_keys: crate::fabric::auth::FabricKeyring,
    wire_shapes: WireShapes,
    closed: AtomicBool,
    shutdown_done: AtomicBool,
    /// 只有优雅路径跑完才置位；取消或 emergency stop 收尾的都保持 false，重复调用据此如实返回。
    shutdown_graceful: AtomicBool,
    over_capacity: AtomicBool,
    shutdown_lock: TokioMutex<()>,
    task_failed: AtomicBool,
    /// 与 `task_failed` 同时置位，供宿主订阅：readiness 只让流量绕开，进程要靠它进入终局退出。
    task_failure_signal: watch::Sender<bool>,
    task_failure_count: AtomicU64,
    task_failures: Mutex<Vec<String>>,
    close_notify: Notify,
    membership: Mutex<Option<Arc<dyn MembershipBackend>>>,
    membership_epoch: AtomicU64,
    membership_epoch_tx: Mutex<Option<watch::Sender<u64>>>,
    listener: Mutex<Option<SocketAddr>>,
    gossip_addr: Mutex<Option<SocketAddr>>,
    /// 实际绑定的 (cluster, gossip) 地址；端口 0 时与配置值不同，只在网络启动后写一次。无 UDP 后端时 gossip 为 None。
    bound: OnceLock<(SocketAddr, Option<SocketAddr>)>,
    local_push: OnceLock<LocalPushFn>,
    user_fanout: delivery::user_fanout::UserFanout,
    dialing: Mutex<HashSet<NodeId>>,
    dial_backoff: DialBackoff,
    inbound_warnings: InboundWarnings,
    cluster_consistent: ClusterConsistent,
    #[cfg(test)]
    accepted_connections: AtomicU64,
    #[cfg(test)]
    dial_attempts: AtomicU64,
    #[cfg(test)]
    seed_refresh_ticks: AtomicU64,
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

/// 接收侧必须重复发送侧的整套 kind policy：链路上没有完整性保护，注入一条本机没有对应 capability 的 kind 时传输层要自己挡掉，不能只靠上层 NoRoute。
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

mod builder;
mod delivery;
#[cfg(any(test, feature = "testing"))]
mod direct;
mod discovery;
mod kind_policy;
mod lifecycle;
mod membership_projection;
mod mesh;
mod peak;
mod placement;
mod results;
mod status;
mod wire_shapes;

pub use builder::FabricBuilder;
pub(crate) use delivery::user_fanout::NoRouteConfirmations;
pub use delivery::{Traced, UserPushError};
#[cfg(any(test, feature = "testing"))]
pub use direct::{tcp_pair, CountingHandler, EchoHandler};
pub use placement::probe::PLACEMENT_PROBE_TTL;
pub use placement::{DegradedReason, PlacementAgreement, ResidentHosts, SchedulerPlacement};
pub use status::LocalPushError;

use kind_policy::{capabilities_allow_kind, kind_is_accepted, required_capability};
use lifecycle::shutdown::session_departure_hook;
use lifecycle::tasks::{
    drain_tasks, local_hello, register_task, retire_session, session_failure_hook,
};
use lifecycle::warnings::warn_first_peer;
use lifecycle::{boot_inner, boot_inner_with_shapes};
use membership_projection::{allowed_peers, peer_is_current_and_allowed, MembershipProjection};
use mesh::accept::accept_loop;
use mesh::backoff::{DialBackoff, InboundWarnings};
use mesh::{
    departed_in_view, gossip_ticks, install_session, mesh_loop, session_admissible,
    ClusterConsistent,
};
use placement::interceptor::PlacementProbeHandler;
use placement::probe::PlacementProbes;
use results::{
    emergency_stop_inner, AckSummary, NodeTargets, RejectSummary, SessionTarget, SessionTargets,
};
use wire_shapes::start_session;

#[cfg(test)]
use direct::{install_direct_session, wait_credit};
#[cfg(test)]
use lifecycle::boot_inner_with_seed_lookup;
#[cfg(test)]
use lifecycle::tasks::{advertised_with_actual_port, busy_ratio_exceeds_threshold};
#[cfg(test)]
use mesh::{dial_peer, next_gossip_peer, update_members};
#[cfg(test)]
pub(crate) use placement::echo::ProbeFrame;
#[cfg(test)]
use placement::probe::PLACEMENT_PROBE_SILENCE;

#[cfg(test)]
mod tests;
