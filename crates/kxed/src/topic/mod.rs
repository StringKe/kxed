use crate::connection::TopicSink;
use bytes::Bytes;
use kxed_runtime::fabric::Reject;
use kxed_runtime::fabric::TopicId;
use parking_lot::Mutex;
use std::collections::HashMap;
use std::fmt::Write as _;
use std::hash::BuildHasher;
use std::sync::atomic::Ordering;
use std::sync::{Arc, LazyLock};

pub(crate) mod bus;
mod contract;
pub(crate) mod dispatch;
mod events;
mod filtered;
mod members;
mod pattern;
mod state;
mod subscription;

pub(crate) use contract::broadcast_named;
pub(crate) use dispatch::{
    bounded_websocket_text, broadcast_except_with_runtime, event_frame, event_json_bytes,
    event_json_category, event_json_reject, event_websocket_text, fanout_local, push_with_runtime,
    validated_websocket_text,
};
#[cfg(test)]
pub(crate) use dispatch::{
    broadcast_with_runtime, websocket_event_frame, UTF8_PROBE_CODEC, UTF8_PROBE_VALIDATIONS,
};
pub use events::{TopicEvents, TOPIC_LAGGED};
pub(crate) use filtered::{send_filtered, FilteredSend};
pub(crate) use pattern::{path_of, route_of};
use state::{TopicPublished, TopicState};
pub(crate) use subscription::subscribe;
pub use subscription::{TopicMessage, TopicSubscription};

const TOPIC_SHARDS: usize = 64;
pub(crate) const TOPICS_PER_CONNECTION_CAPACITY: usize = 256;
/// 进程级 topic 成员上限按连接上限缩放：每条连接平均 16 个，默认 4096 条连接时为 65536。
pub(crate) const TOPIC_MEMBERSHIPS_PER_CONNECTION: usize = 16;
const TOPIC_KEY_BYTE_CAPACITY: usize = 16 * 1024 * 1024;
type TopicShard = Mutex<HashMap<Arc<str>, Arc<TopicState>>>;

static EMPTY_TOPIC_SNAPSHOT: LazyLock<TopicSnapshot> = LazyLock::new(|| TopicSnapshot {
    published: Arc::new(TopicPublished::empty()),
    wire_topic: None,
});

#[derive(Clone)]
pub(crate) struct TopicSnapshot {
    published: Arc<TopicPublished>,
    wire_topic: Option<TopicId>,
}

impl TopicSnapshot {
    pub(crate) fn connections(&self) -> &HashMap<u64, Arc<TopicSink>> {
        self.published.connections()
    }

    pub(crate) fn has_websocket(&self) -> bool {
        self.published.has_websocket()
    }

    pub(crate) fn destination(&self, topic: &str) -> TopicId {
        self.wire_topic.clone().unwrap_or_else(|| {
            record_topic_destination_copy(topic);
            TopicId(Bytes::copy_from_slice(topic.as_bytes()))
        })
    }
}

struct TopicOwner(Arc<str>);

impl AsRef<[u8]> for TopicOwner {
    fn as_ref(&self) -> &[u8] {
        self.0.as_bytes()
    }
}

#[derive(Clone)]
pub(crate) struct TopicFanout {
    inner: Arc<TopicRegistry>,
}

struct TopicRegistry {
    shards: Box<[TopicShard]>,
    hash: std::collections::hash_map::RandomState,
    memberships: Arc<tokio::sync::Semaphore>,
    membership_capacity: usize,
    key_bytes: Arc<tokio::sync::Semaphore>,
    connection_rejects: std::sync::atomic::AtomicU64,
    process_rejects: std::sync::atomic::AtomicU64,
    key_rejects: std::sync::atomic::AtomicU64,
    wire_drops: std::sync::atomic::AtomicU64,
    subscription_drops: std::sync::atomic::AtomicU64,
    filter_panics: std::sync::atomic::AtomicU64,
}

impl TopicFanout {
    pub(crate) fn new(membership_capacity: usize) -> Self {
        Self {
            inner: Arc::new(TopicRegistry {
                shards: (0..TOPIC_SHARDS)
                    .map(|_| Mutex::new(HashMap::new()))
                    .collect(),
                hash: std::collections::hash_map::RandomState::new(),
                memberships: Arc::new(tokio::sync::Semaphore::new(membership_capacity)),
                membership_capacity,
                key_bytes: Arc::new(tokio::sync::Semaphore::new(TOPIC_KEY_BYTE_CAPACITY)),
                connection_rejects: std::sync::atomic::AtomicU64::new(0),
                process_rejects: std::sync::atomic::AtomicU64::new(0),
                key_rejects: std::sync::atomic::AtomicU64::new(0),
                wire_drops: std::sync::atomic::AtomicU64::new(0),
                subscription_drops: std::sync::atomic::AtomicU64::new(0),
                filter_panics: std::sync::atomic::AtomicU64::new(0),
            }),
        }
    }

    pub(crate) fn reserve(&self) -> std::result::Result<tokio::sync::OwnedSemaphorePermit, Reject> {
        self.inner
            .memberships
            .clone()
            .try_acquire_owned()
            .map_err(|_| {
                self.inner.process_rejects.fetch_add(1, Ordering::Relaxed);
                Reject::Busy
            })
    }

    /// 某条 sink 的 wire 无法表示这一帧而被单独跳过的次数。
    pub(crate) fn record_wire_drop(&self) {
        self.inner.wire_drops.fetch_add(1, Ordering::Relaxed);
    }

    pub(crate) fn record_subscription_drop(&self) {
        self.inner
            .subscription_drops
            .fetch_add(1, Ordering::Relaxed);
    }

    pub(crate) fn record_filter_panic(&self) {
        self.inner.filter_panics.fetch_add(1, Ordering::Relaxed);
    }

    pub(crate) fn record_connection_reject(&self) {
        self.inner
            .connection_rejects
            .fetch_add(1, Ordering::Relaxed);
    }

    pub(crate) fn join(
        &self,
        topic: &str,
        id: u64,
        sink: TopicSink,
    ) -> std::result::Result<Arc<str>, Reject> {
        let mut shard = self.shard(topic).lock();
        if let Some((canonical, state)) = shard.get_key_value(topic) {
            let canonical = canonical.clone();
            state.insert(id, sink);
            return Ok(canonical);
        }
        let key_bytes = self
            .inner
            .key_bytes
            .clone()
            .try_acquire_many_owned(topic.len() as u32)
            .map_err(|_| {
                self.inner.key_rejects.fetch_add(1, Ordering::Relaxed);
                Reject::Busy
            })?;
        let canonical: Arc<str> = Arc::from(topic);
        let wire_topic = TopicId(Bytes::from_owner(TopicOwner(canonical.clone())));
        shard.insert(
            canonical.clone(),
            Arc::new(TopicState::new(topic, id, sink, wire_topic, key_bytes)),
        );
        Ok(canonical)
    }

    pub(crate) fn leave(&self, topic: &str, id: u64) {
        let mut shard = self.shard(topic).lock();
        let remove_topic = shard.get(topic).is_some_and(|state| state.remove(id) == 0);
        if remove_topic {
            shard.remove(topic);
        }
    }

    pub(crate) fn leave_all(
        &self,
        id: u64,
        topics: HashMap<Arc<str>, tokio::sync::OwnedSemaphorePermit>,
    ) {
        for (topic, permit) in topics {
            self.leave(&topic, id);
            drop(permit);
        }
    }

    pub(crate) fn snapshot(&self, topic: &str) -> TopicSnapshot {
        let state = self.shard(topic).lock().get(topic).cloned();
        state
            .map(|state| TopicSnapshot {
                published: state.snapshot(),
                wire_topic: Some(state.wire_topic()),
            })
            .unwrap_or_else(|| EMPTY_TOPIC_SNAPSHOT.clone())
    }

    pub(crate) fn prune_closed(&self, topic: &str, ids: &[u64]) {
        let mut shard = self.shard(topic).lock();
        let remove_topic = shard
            .get(topic)
            .is_some_and(|state| state.prune_closed(ids) == 0);
        if remove_topic {
            shard.remove(topic);
        }
    }

    fn shard(&self, topic: &str) -> &TopicShard {
        let index = self.inner.hash.hash_one(topic) as usize % self.inner.shards.len();
        &self.inner.shards[index]
    }

    pub(crate) fn render_metrics(&self, output: &mut String) {
        let active = self.inner.membership_capacity - self.inner.memberships.available_permits();
        let key_bytes = TOPIC_KEY_BYTE_CAPACITY - self.inner.key_bytes.available_permits();
        fn help(output: &mut String, name: &str, text: &str) {
            let _ = writeln!(output, "# HELP {name} {text}");
        }
        help(
            output,
            "kxed_topic_memberships",
            "Topic memberships held by local connections.",
        );
        let _ = writeln!(output, "# TYPE kxed_topic_memberships gauge");
        let _ = writeln!(output, "kxed_topic_memberships {active}");
        help(
            output,
            "kxed_topic_key_bytes",
            "Bytes of topic names held by the local topic registry.",
        );
        let _ = writeln!(output, "# TYPE kxed_topic_key_bytes gauge");
        let _ = writeln!(output, "kxed_topic_key_bytes {key_bytes}");
        help(
            output,
            "kxed_topic_admission_reject_total",
            "Topic joins refused, by the limit that was reached.",
        );
        let _ = writeln!(output, "# TYPE kxed_topic_admission_reject_total counter");
        for (scope, value) in [
            (
                "connection",
                self.inner.connection_rejects.load(Ordering::Relaxed),
            ),
            (
                "process",
                self.inner.process_rejects.load(Ordering::Relaxed),
            ),
            ("key_bytes", self.inner.key_rejects.load(Ordering::Relaxed)),
        ] {
            let _ = writeln!(
                output,
                "kxed_topic_admission_reject_total{{scope=\"{scope}\"}} {value}"
            );
        }
        help(
            output,
            "kxed_topic_wire_drop_total",
            "Topic frames skipped for a member whose wire cannot carry them.",
        );
        let _ = writeln!(output, "# TYPE kxed_topic_wire_drop_total counter");
        let _ = writeln!(
            output,
            "kxed_topic_wire_drop_total {}",
            self.inner.wire_drops.load(Ordering::Relaxed)
        );
        help(
            output,
            "kxed_topic_subscription_drop_total",
            "Topic messages dropped because a server-side subscription queue was full.",
        );
        let _ = writeln!(output, "# TYPE kxed_topic_subscription_drop_total counter");
        let _ = writeln!(
            output,
            "kxed_topic_subscription_drop_total {}",
            self.inner.subscription_drops.load(Ordering::Relaxed)
        );
        help(
            output,
            "kxed_topic_outbound_filter_panic_total",
            "Topic frames dropped because a connection's outbound filter panicked.",
        );
        let _ = writeln!(
            output,
            "# TYPE kxed_topic_outbound_filter_panic_total counter"
        );
        let _ = writeln!(
            output,
            "kxed_topic_outbound_filter_panic_total {}",
            self.inner.filter_panics.load(Ordering::Relaxed)
        );
    }
}

#[inline]
fn record_topic_destination_copy(_topic: &str) {
    #[cfg(test)]
    if _topic == TOPIC_COPY_PROBE {
        TOPIC_COPY_PROBE_COPIES.fetch_add(1, Ordering::Relaxed);
    }
}

#[cfg(test)]
#[inline]
pub(super) fn record_snapshot_entry_copies(_entries: usize) {
    TOPIC_SNAPSHOT_ENTRY_COPIES.fetch_add(_entries, Ordering::Relaxed);
}

#[cfg(test)]
pub(crate) const TOPIC_COPY_PROBE: &str = "kxed-internal-topic-copy-probe";
#[cfg(test)]
pub(crate) static TOPIC_COPY_PROBE_COPIES: std::sync::atomic::AtomicUsize =
    std::sync::atomic::AtomicUsize::new(0);
#[cfg(test)]
pub(crate) static TOPIC_SNAPSHOT_ENTRY_COPIES: std::sync::atomic::AtomicUsize =
    std::sync::atomic::AtomicUsize::new(0);
#[cfg(test)]
pub(crate) const TOPIC_SNAPSHOT_COPY_PROBE: &str = "kxed-internal-topic-snapshot-copy-probe";
