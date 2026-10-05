//! kxed Fabric：成员、tell/ask、信用、session。不进应用 prelude。

#![cfg_attr(docsrs, feature(doc_cfg))]

const _: () = chitchat::REQUIRES_KXED_PATCH_CRATES_IO_IN_ROOT_CARGO_TOML; // 上游 chitchat 没有这个常量：漏配 [patch.crates-io] 时在这里编译失败。

mod ask_table;
mod auth;
mod budget;
mod codec;
mod config;
mod executor;
#[cfg(feature = "fuzz")]
#[doc(hidden)]
pub mod fuzz_entry;
mod handle;
mod inbound;
mod membership;
mod metrics;
mod parts;
pub mod placement;
mod session;
mod task_gate;
mod task_load;
mod types;
mod wire_shape;

/// 与 `kxed_core::ConfigError` 区分：这里只覆盖 Fabric 自己的 PSK、seed 与 wire shape 校验。
pub use config::{
    allowed_process_local, ConfigError as FabricConfigError, FabricConfig, FabricDetector,
    FabricPsk, MIN_PSK_BYTES,
};
pub use handle::FabricHandle;
pub use handle::PLACEMENT_PROBE_TTL;
#[cfg(any(test, feature = "testing"))]
#[cfg_attr(docsrs, doc(cfg(feature = "testing")))]
pub use handle::{tcp_pair, CountingHandler, EchoHandler};
pub use handle::{
    DegradedReason, LocalPushInstalled, PlacementAgreement, ResidentHosts, SchedulerPlacement,
    Traced, UserPushError,
};
pub use metrics::Metrics;
pub use parts::{EnvelopeParts, ReplyParts};
pub use session::{PresenceEntry, PresenceTable, HELLO_VERSION};
pub use task_gate::TaskAdmissionGates;
pub use task_load::TaskLoadSnapshot;
pub use types::{
    allows_metadata_kind, is_credit_floor_kind, is_presence_control_kind, is_resident_kind,
    is_task_transport_kind, AckErr, AskErr, AskHandlerError, ConnId, Dest, Envelope, InboundMode,
    MailboxHandler, NodeCapabilities, NodeId, Reject, TopicId, Uid, ACK_BATCH_IDS, ACK_SLOTS,
    APP_INBOUND, ASK_SLOTS, BATCH_BYTES, BATCH_FRAMES, CREDIT_BATCH, CTRL_Q, HANDLER_PANIC_PAYLOAD,
    INITIAL_CREDIT, KIND_BROADCAST, KIND_BROADCAST_EVENT, KIND_CONNECTION_EVENT,
    KIND_CONNECTION_PUSH, KIND_CRON_SEEN, KIND_EVENT, KIND_JOB_DELAY_CANCEL,
    KIND_JOB_DELAY_SCHEDULE, KIND_JOB_STEAL, KIND_PLACEMENT_VIEW, KIND_PLUGIN_SESSION,
    KIND_PRESENCE_EVICT, KIND_PRESENCE_PUT, KIND_PRESENCE_SYNC, KIND_RESERVED, KIND_RESIDENT_CALL,
    KIND_RESIDENT_NOTIFY, KIND_RESIDENT_RELEASE, KIND_TASK_CANCEL, KIND_TASK_CHILD_ADMIT,
    KIND_TASK_CRON_ADMIT, KIND_TASK_CRON_CANCEL, KIND_TASK_CRON_LOOKUP, KIND_TASK_CRON_OCCURRENCES,
    KIND_TASK_CRON_SEEN_HANDOFF, KIND_TASK_EXECUTE, KIND_TASK_RESULT, KIND_TASK_ROOT_ADMIT,
    KIND_TASK_SETTLE, KIND_TASK_STATUS, KIND_TASK_TIMER_HANDOFF, MAX_METADATA, MAX_NODES,
    MAX_PAYLOAD, PEER_ACK_SLOTS, PEER_ASK_SLOTS, PROBE_CREDIT_RESERVE, REPLY_Q, TRACE_LEN,
};
pub use wire_shape::{WireShape, MAX_WIRE_SHAPES};

#[cfg(test)]
mod tests;
