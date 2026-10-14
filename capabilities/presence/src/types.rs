use crate::frame::{FrameSink, FrameValidator};
use crate::tracking::TopicFrame;
use kxed_fabric::{ConnId, Uid, MAX_PAYLOAD};
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use std::time::{Duration, Instant};

pub const CONNECTION_OUTBOUND_CAPACITY: usize = 256;
pub(super) const CONNECTION_SHARDS: usize = 64;
/// 为最大的 postcard Presence 控制 envelope 和 Node 目的地址预留空间。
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

#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum PresenceStartError {
    /// 关闭后的 runtime 仍按 Fabric 的 (node, generation) 执行清理：析构清空本机 route，重试的 shutdown 向对端发 Empty，
    /// 同一身份上的后继 runtime 发布的路由会被前任删除。
    #[error("this FabricHandle already hosts a PresenceRuntime; rebuild Presence together with its Fabric")]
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
