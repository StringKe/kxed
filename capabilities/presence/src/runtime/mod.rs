mod decode;
mod envelope;
mod frame_retry;
mod lifecycle;
mod owner_version;
mod preempt;
mod publication;
mod reconcile;
mod shutdown;
mod state;
mod sync;
mod sync_backoff;
mod sync_health;

pub use lifecycle::PresenceRuntime;

use decode::{decode_evict, decode_put, decode_sync};
pub(crate) use frame_retry::FrameRetry;
use owner_version::{current_version, OwnerVersion};
use preempt::Preempted;
use publication::Publication;
use reconcile::reconcile_loop;
use sync_health::{SyncFailure, SyncHealth};

use crate::connections::ConnMap;
use crate::frame::{ClientFrame, FrameDeliveryError, FrameSink, FrameValidator};
use crate::types::{
    Evict, PendingSync, PresenceShutdownError, PresenceStartError, Put, SyncFrame, SyncedPeer,
    END_ACK_DEADLINE, EVICT_TOMBSTONE_CAPACITY, FRAME_RETRY_LIMIT, FULL_SYNC_INTERVAL,
    MAX_SEQUENCE_LEAD, MAX_UID_BYTES, OWNER_SWEEP_BATCH, PRESENCE_OWNER_ROUTE_CAPACITY,
    PRESENCE_TOPIC, RECONCILE_INTERVAL, SHUTDOWN_LIMIT,
};
use bytes::Bytes;
use futures_util::stream::{FuturesUnordered, StreamExt};
use kxed_fabric::{
    AckErr, ConnId, Dest, Envelope, FabricHandle, NodeId, Reject, TopicId, Uid,
    KIND_CONNECTION_PUSH, KIND_PRESENCE_EVICT, KIND_PRESENCE_PUT, KIND_PRESENCE_SYNC, MAX_PAYLOAD,
};
use parking_lot::{Mutex, MutexGuard};
use serde::Deserialize;
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, OnceLock, Weak};
use std::time::{Duration, Instant};
use tokio::sync::{Mutex as AsyncMutex, Notify};
use tokio::task::JoinHandle;
use tokio::time::Instant as TokioInstant;
