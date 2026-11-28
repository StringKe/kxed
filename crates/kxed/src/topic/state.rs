#[cfg(test)]
use super::{record_snapshot_entry_copies, TOPIC_SNAPSHOT_COPY_PROBE};
use crate::connection::{ConnectionWire, TopicSink};
use arc_swap::ArcSwap;
use kxed_runtime::fabric::TopicId;
use kxed_runtime::presence::FrameSink;
use parking_lot::Mutex;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

type StableSink = Arc<TopicSink>;
type TopicConnections = HashMap<u64, StableSink>;
type TopicChanges = HashMap<u64, TopicChange>;

pub(super) struct TopicPublished {
    connections: TopicConnections,
    websockets: usize,
}

impl TopicPublished {
    pub(super) fn empty() -> Self {
        Self {
            connections: HashMap::new(),
            websockets: 0,
        }
    }

    pub(super) fn connections(&self) -> &TopicConnections {
        &self.connections
    }

    pub(super) fn has_websocket(&self) -> bool {
        self.websockets != 0
    }
}

enum TopicChange {
    Upsert(StableSink),
    Remove,
}

struct TopicUpdates {
    pending: TopicChanges,
    building: Option<Arc<TopicChanges>>,
    memberships: usize,
}

pub(super) struct TopicState {
    published: ArcSwap<TopicPublished>,
    updates: Mutex<TopicUpdates>,
    rebuild: Mutex<()>,
    dirty: AtomicBool,
    rebuilding: AtomicBool,
    wire_topic: TopicId,
    _key_bytes: tokio::sync::OwnedSemaphorePermit,
    #[cfg(test)]
    copy_probe: bool,
}

impl TopicState {
    pub(super) fn new(
        _topic: &str,
        id: u64,
        sink: TopicSink,
        wire_topic: TopicId,
        key_bytes: tokio::sync::OwnedSemaphorePermit,
    ) -> Self {
        let websockets = usize::from(matches!(sink.wire, ConnectionWire::WebSocket));
        Self {
            published: ArcSwap::from_pointee(TopicPublished {
                connections: HashMap::from([(id, Arc::new(sink))]),
                websockets,
            }),
            updates: Mutex::new(TopicUpdates {
                pending: HashMap::new(),
                building: None,
                memberships: 1,
            }),
            rebuild: Mutex::new(()),
            dirty: AtomicBool::new(false),
            rebuilding: AtomicBool::new(false),
            wire_topic,
            _key_bytes: key_bytes,
            #[cfg(test)]
            copy_probe: _topic == TOPIC_SNAPSHOT_COPY_PROBE,
        }
    }

    pub(super) fn insert(&self, id: u64, sink: TopicSink) -> usize {
        let mut updates = self.updates.lock();
        let published = self.published.load();
        if effective_sink(&updates, &published, id).is_none() {
            updates.memberships += 1;
        }
        updates
            .pending
            .insert(id, TopicChange::Upsert(Arc::new(sink)));
        self.mark_dirty(&updates);
        updates.memberships
    }

    pub(super) fn remove(&self, id: u64) -> usize {
        let mut updates = self.updates.lock();
        let published = self.published.load();
        if effective_sink(&updates, &published, id).is_some() {
            stage_remove(&mut updates, &published, id);
        }
        self.mark_dirty(&updates);
        updates.memberships
    }

    pub(super) fn prune_closed(&self, ids: &[u64]) -> usize {
        let mut updates = self.updates.lock();
        let published = self.published.load();
        for id in ids {
            let closed = effective_sink(&updates, &published, *id)
                .is_some_and(|sink| sink.sender.is_closed());
            if closed {
                stage_remove(&mut updates, &published, *id);
            }
        }
        self.mark_dirty(&updates);
        updates.memberships
    }

    pub(super) fn snapshot(&self) -> Arc<TopicPublished> {
        if !self.needs_rebuild() {
            return self.published.load_full();
        }
        let _rebuild = self.rebuild.lock();
        if !self.needs_rebuild() {
            return self.published.load_full();
        }
        let (base, changes) = {
            let mut updates = self.updates.lock();
            if updates.pending.is_empty() {
                self.dirty.store(false, Ordering::Release);
                return self.published.load_full();
            }
            self.rebuilding.store(true, Ordering::Release);
            self.dirty.store(false, Ordering::Release);
            let changes = Arc::new(std::mem::take(&mut updates.pending));
            updates.building = Some(changes.clone());
            (self.published.load_full(), changes)
        };
        #[cfg(test)]
        if self.copy_probe {
            let upserts = changes
                .values()
                .filter(|change| matches!(change, TopicChange::Upsert(_)))
                .count();
            record_snapshot_entry_copies(base.connections.len() + upserts);
        }
        let next = Arc::new(apply_changes(&base, &changes));
        self.published.store(next.clone());
        self.updates.lock().building = None;
        self.rebuilding.store(false, Ordering::Release);
        next
    }

    pub(super) fn wire_topic(&self) -> TopicId {
        self.wire_topic.clone()
    }

    fn mark_dirty(&self, updates: &TopicUpdates) {
        self.dirty
            .store(!updates.pending.is_empty(), Ordering::Release);
    }

    fn needs_rebuild(&self) -> bool {
        self.dirty.load(Ordering::Acquire) || self.rebuilding.load(Ordering::Acquire)
    }
}

fn effective_sink<'a>(
    updates: &'a TopicUpdates,
    published: &'a TopicPublished,
    id: u64,
) -> Option<&'a StableSink> {
    match updates.pending.get(&id) {
        Some(TopicChange::Upsert(sink)) => return Some(sink),
        Some(TopicChange::Remove) => return None,
        None => {}
    }
    base_sink(updates, published, id)
}

fn base_sink<'a>(
    updates: &'a TopicUpdates,
    published: &'a TopicPublished,
    id: u64,
) -> Option<&'a StableSink> {
    if let Some(change) = updates
        .building
        .as_ref()
        .and_then(|changes| changes.get(&id))
    {
        return match change {
            TopicChange::Upsert(sink) => Some(sink),
            TopicChange::Remove => None,
        };
    }
    published.connections.get(&id)
}

fn stage_remove(updates: &mut TopicUpdates, published: &TopicPublished, id: u64) {
    updates.memberships -= 1;
    if base_sink(updates, published, id).is_some() {
        updates.pending.insert(id, TopicChange::Remove);
    } else {
        updates.pending.remove(&id);
    }
}

fn apply_changes(base: &TopicPublished, changes: &TopicChanges) -> TopicPublished {
    let mut connections = base.connections.clone();
    let mut websockets = base.websockets;
    for (id, change) in changes {
        let next = match change {
            TopicChange::Upsert(sink) => Some(sink.clone()),
            TopicChange::Remove => None,
        };
        let previous = match next {
            Some(sink) => connections.insert(*id, sink),
            None => connections.remove(id),
        };
        if previous.is_some_and(|sink| matches!(sink.wire, ConnectionWire::WebSocket)) {
            websockets -= 1;
        }
        if connections
            .get(id)
            .is_some_and(|sink| matches!(sink.wire, ConnectionWire::WebSocket))
        {
            websockets += 1;
        }
    }
    TopicPublished {
        connections,
        websockets,
    }
}
