use crate::frame::{FrameSink, FrameValidator};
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
pub(super) const PRESENCE_OWNER_ROUTE_CAPACITY: u64 = 8_192;
pub(super) const OWNER_SWEEP_BATCH: usize = 256;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PresenceShutdownError {
    Timeout,
    Task(String),
    FinalSnapshot(String),
    Multiple(Vec<String>),
}

impl std::fmt::Display for PresenceShutdownError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Timeout => formatter.write_str("presence reconciliation did not stop within 1s"),
            Self::Task(error) => write!(formatter, "presence reconciliation failed: {error}"),
            Self::FinalSnapshot(error) => {
                write!(
                    formatter,
                    "presence final snapshot was not accepted: {error}"
                )
            }
            Self::Multiple(errors) => formatter.write_str(&errors.join("; ")),
        }
    }
}

impl std::error::Error for PresenceShutdownError {}

#[derive(Clone)]
pub(super) struct ConnEntry {
    pub(super) id: ConnId,
    pub(super) sink: Arc<dyn FrameSink>,
    pub(super) max_payload: usize,
    pub(super) validator: Option<FrameValidator>,
}

pub(super) type ConnList = Arc<[ConnEntry]>;

#[derive(Clone, Serialize, Deserialize)]
pub(crate) struct Put {
    pub(crate) uid: Uid,
    pub(crate) node: u128,
    pub(crate) generation: u64,
    pub(crate) seq: u64,
}

#[derive(Clone, Serialize, Deserialize)]
pub(crate) struct Evict {
    pub(crate) uid: Uid,
    pub(crate) node: u128,
    pub(crate) generation: u64,
    pub(crate) seq: u64,
}

#[derive(Clone, Serialize, Deserialize)]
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
}

#[derive(Clone, Copy)]
pub(super) struct OwnerVersion {
    pub(super) generation: u64,
    pub(super) revision: u64,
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
