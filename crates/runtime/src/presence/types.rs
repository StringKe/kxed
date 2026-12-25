use crate::fabric::{ConnId, MAX_PAYLOAD, Uid};
use crate::presence::frame::{FrameSink, FrameValidator};
use crate::presence::tracking::TopicFrame;
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// 单条客户端连接的出站队列条数上限。
pub const CONNECTION_OUTBOUND_CAPACITY: usize = 256;
pub(super) const CONNECTION_SHARDS: usize = 64;
/// 单条连接绑定 `Uid` 的字节上限，预留控制信封与节点目的地址开销。
pub const MAX_UID_BYTES: usize = MAX_PAYLOAD - 128;
pub(super) const RECONCILE_INTERVAL: Duration = Duration::from_millis(250);
pub(super) const FULL_SYNC_INTERVAL: Duration = Duration::from_secs(5);
pub(super) const FRAME_RETRY_LIMIT: Duration = Duration::from_millis(500);
pub(super) const END_ACK_DEADLINE: Duration = Duration::from_secs(1);
pub(super) const SHUTDOWN_LIMIT: Duration = Duration::from_secs(1);
pub(crate) const PRESENCE_TOPIC: &[u8] = b"presence";
pub(super) const DEFAULT_OWNER_ROUTES: u64 = 8_192;
/// 与 Fabric PresenceTable 的全表 route 上限相同，单个 owner 不可能持有更多。
pub(super) const MAX_OWNER_ROUTES: u64 = 262_144;
pub(super) const OWNER_SWEEP_BATCH: usize = 256;
pub(super) const EVICT_TOMBSTONE_CAPACITY: usize = 8_192;
pub(super) const MAX_SEQUENCE_LEAD: Duration = Duration::from_secs(24 * 60 * 60);

/// [`PresenceRuntime`](crate::presence::PresenceRuntime) 排空与停机阶段可能返回的错误。
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum PresenceShutdownError {
    #[error("presence cleanup deadline elapsed")]
    Timeout,
    #[error("presence reconciliation failed: {0}")]
    Task(String),
    #[error("presence final snapshot was not accepted: {0}")]
    FinalSnapshot(String),
    #[error("{}", .0.join("; "))]
    Multiple(Vec<String>),
}

/// 启动 [`PresenceRuntime`](crate::presence::PresenceRuntime) 失败的原因。
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum PresenceStartError {
    /// 同一个 `FabricHandle` 只能挂载一个 `PresenceRuntime`，避免前任清理流程误删后继实例的路由状态。
    #[error(
        "this FabricHandle already hosts a PresenceRuntime; rebuild Presence together with its Fabric"
    )]
    FabricInUse,
}

#[derive(Clone)]
pub(super) struct ConnEntry {
    pub(super) id: ConnId,
    pub(super) sink: Arc<dyn FrameSink>,
    pub(super) max_payload: usize,
    pub(super) validator: Option<FrameValidator>,
}

pub(super) type ConnList = Arc<[ConnEntry]>;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Put {
    pub(crate) uid: Uid,
    pub(crate) node: u128,
    pub(crate) generation: u64,
    pub(crate) seq: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Evict {
    pub(crate) uid: Uid,
    pub(crate) node: u128,
    pub(crate) generation: u64,
    pub(crate) seq: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum SyncFrame {
    Begin {
        node: u128,
        generation: u64,
        revision: u64,
        count: u64,
    },
    Entry {
        node: u128,
        generation: u64,
        revision: u64,
        uid: Uid,
        seq: u64,
    },
    End {
        node: u128,
        generation: u64,
        revision: u64,
        count: u64,
    },
    Empty {
        node: u128,
        generation: u64,
        revision: u64,
    },
    /// 按 uid 断开连接的通知，不改路由表：每个进程只关闭自己持有的那几条，所以发给全部存活进程而不是 owner。
    Disconnect {
        node: u128,
        generation: u64,
        seq: u64,
        uid: Uid,
        code: u16,
    },
    /// 成员跟踪的同步帧，与路由快照各自维护序号，见 `tracking.rs`。
    Topic(TopicFrame),
}

#[derive(Clone, Copy)]
pub(super) struct PendingSync {
    pub(super) generation: u64,
    pub(super) revision: u64,
    pub(super) expected: u64,
    pub(super) seen: u64,
}

#[derive(Clone, Copy)]
pub(super) struct SyncedPeer {
    pub(super) generation: u64,
    pub(super) recovery_revision: u64,
    pub(super) completed_at: Instant,
}
