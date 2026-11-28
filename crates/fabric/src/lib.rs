//! `kxed` 内部多进程组网底座，提供加密成员发现、点对点会话、信用流控、有界信箱、跨节点 `tell`/`ask` 与一致性放置视图。

#![cfg_attr(docsrs, feature(doc_cfg))]

mod ask_table;
mod auth;
mod budget;
mod codec;
mod config;
pub mod discovery;
mod executor;
#[cfg(feature = "fuzz")]
#[doc(hidden)]
pub mod fuzz_entry;
mod handle;
mod inbound;
pub mod membership;
mod metrics;
mod parts;
pub mod placement;
mod session;
mod sync;
mod task_gate;
mod task_load;
mod types;
mod wire_shape;

pub use config::{
    allowed_process_local, cluster_consistent_digest, cluster_consistent_fingerprints,
    configures_cluster, FabricConfigError, FabricDetector, FabricDiscoveryMode,
    FabricMembershipBackend, FabricPsk, FabricSettings, DEFAULT_MULTICAST_ADDR, MIN_PSK_BYTES,
};
pub use discovery::{
    DiscoveryCancel, DiscoveryCtx, MulticastDiscovery, PeerDiscovery, PeerSink, SeedDiscovery,
    StaticPeerDiscovery, StorageDiscovery, StorageDiscoveryClient,
};
#[cfg(any(test, feature = "testing"))]
#[cfg_attr(docsrs, doc(cfg(feature = "testing")))]
pub use handle::{tcp_pair, CountingHandler, EchoHandler};
pub use handle::{
    DegradedReason, LocalPushError, PlacementAgreement, ResidentHosts, SchedulerPlacement, Traced,
    UserPushError,
};
pub use handle::{FabricBuilder, FabricHandle, PLACEMENT_PROBE_TTL};
pub use membership::{
    ChitchatMembership, GossipMetricsSnapshot, LivePeer, LivePeerSnapshot, MembershipBackend,
    MembershipTermination, StaticMembership, StaticPeer,
};
pub use metrics::Metrics;
pub use parts::{EnvelopeParts, ReplyParts};
pub use session::{PresenceEntry, PresenceTable, HELLO_VERSION};
pub use task_gate::TaskAdmissionGates;
pub use task_load::TaskLoadSnapshot;
pub use types::{
    allows_metadata_kind, is_credit_floor_kind, is_presence_control_kind, is_resident_kind,
    is_task_transport_kind, AckError, AskError, AskHandlerError, ConnId, Dest, Envelope,
    InboundMode, MailboxHandler, NodeId, ProcessCapabilities, Reject, TopicId, Uid, ACK_BATCH_IDS,
    ACK_SLOTS, APP_INBOUND, ASK_SLOTS, BATCH_BYTES, BATCH_FRAMES, CREDIT_BATCH, CTRL_Q,
    HANDLER_PANIC_PAYLOAD, INITIAL_CREDIT, KIND_BROADCAST, KIND_BROADCAST_EVENT,
    KIND_CONNECTION_EVENT, KIND_CONNECTION_PUSH, KIND_CRON_SEEN, KIND_EVENT, KIND_JOB_DELAY_CANCEL,
    KIND_JOB_DELAY_SCHEDULE, KIND_JOB_STEAL, KIND_NODE_STAT, KIND_PLACEMENT_VIEW,
    KIND_PLUGIN_SESSION, KIND_PRESENCE_EVICT, KIND_PRESENCE_PUT, KIND_PRESENCE_SYNC, KIND_RESERVED,
    KIND_RESIDENT_CALL, KIND_RESIDENT_NOTIFY, KIND_RESIDENT_RELEASE, KIND_TASK_CANCEL,
    KIND_TASK_CHILD_ADMIT, KIND_TASK_CRON_ADMIT, KIND_TASK_CRON_CANCEL, KIND_TASK_CRON_LOOKUP,
    KIND_TASK_CRON_SEEN_HANDOFF, KIND_TASK_EXECUTE, KIND_TASK_PROGRESS, KIND_TASK_RESULT,
    KIND_TASK_ROOT_ADMIT, KIND_TASK_SETTLE, KIND_TASK_STATUS, KIND_TASK_TIMER_HANDOFF,
    MAX_METADATA, MAX_NODES, MAX_PAYLOAD, PEER_ACK_SLOTS, PEER_ASK_SLOTS, PROBE_CREDIT_RESERVE,
    REPLY_Q, TRACE_LEN,
};
pub use wire_shape::{FabricWireShape, MAX_WIRE_SHAPES};

#[cfg(test)]
mod tests;
