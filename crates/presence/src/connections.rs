use crate::frame::{
    ClientFrame, FrameDeliveryError, FrameSendError, FrameSink, FrameValidator, FrameWire,
};
use crate::types::{ConnEntry, ConnList, CONNECTION_SHARDS};
use kxed_fabric::{ConnId, Reject, Uid, MAX_PAYLOAD};
use parking_lot::Mutex;
use std::collections::{hash_map::RandomState, HashMap};
use std::hash::BuildHasher;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

pub struct ConnMap {
    shards: Box<[Mutex<HashMap<Uid, ConnList>>]>,
    hash: RandomState,
    next: AtomicU64,
}

impl ConnMap {
    pub fn new() -> Self {
        Self {
            shards: (0..CONNECTION_SHARDS)
                .map(|_| Mutex::new(HashMap::new()))
                .collect(),
            hash: RandomState::new(),
            next: AtomicU64::new(1),
        }
    }

    pub fn alloc(&self) -> ConnId {
        ConnId(self.next.fetch_add(1, Ordering::Relaxed))
    }

    pub fn bind<S>(&self, uid: Uid, id: ConnId, sink: S)
    where
        S: FrameSink + 'static,
    {
        self.bind_with_limit(uid, id, sink, MAX_PAYLOAD);
    }

    pub fn bind_with_limit<S>(&self, uid: Uid, id: ConnId, sink: S, max_payload: usize)
    where
        S: FrameSink + 'static,
    {
        self.bind_entry(uid, id, Arc::new(sink), max_payload, None);
    }

    pub fn bind_with_validation<S>(
        &self,
        uid: Uid,
        id: ConnId,
        sink: S,
        max_payload: usize,
        validator: FrameValidator,
    ) where
        S: FrameSink + 'static,
    {
        self.bind_entry(uid, id, Arc::new(sink), max_payload, Some(validator));
    }

    fn bind_entry(
        &self,
        uid: Uid,
        id: ConnId,
        sink: Arc<dyn FrameSink>,
        max_payload: usize,
        validator: Option<FrameValidator>,
    ) {
        let mut inner = self.shard(&uid).lock();
        let mut connections = inner
            .get(&uid)
            .map(|current| {
                current
                    .iter()
                    .filter(|connection| connection.id != id)
                    .cloned()
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        connections.push(ConnEntry {
            id,
            sink,
            max_payload,
            validator,
        });
        inner.insert(uid, Arc::from(connections));
    }

    pub fn unbind(&self, uid: &Uid, id: ConnId) -> bool {
        let mut g = self.shard(uid).lock();
        let Some(current) = g.get(uid).cloned() else {
            return false;
        };
        let remaining: Vec<_> = current
            .iter()
            .filter(|connection| connection.id != id)
            .cloned()
            .collect();
        if remaining.len() == current.len() {
            return false;
        }
        if remaining.is_empty() {
            g.remove(uid);
            true
        } else {
            g.insert(uid.clone(), Arc::from(remaining));
            false
        }
    }

    pub fn send_all(&self, uid: &Uid, frame: ClientFrame) -> Result<(), Reject> {
        self.send_all_detailed(uid, frame)
            .map_err(FrameDeliveryError::reject)
    }

    pub(crate) fn send_all_detailed(
        &self,
        uid: &Uid,
        frame: ClientFrame,
    ) -> Result<(), FrameDeliveryError> {
        let connections = self.live_connections(uid)?;
        let payload_len = match &frame {
            ClientFrame::Event { body, .. } | ClientFrame::Bytes(body) => body.len(),
        };
        let mut binary_wire_bytes = None;
        let mut websocket_wire_bytes = None;
        for connection in connections.iter() {
            if payload_len > connection.max_payload {
                return Err(Reject::TooLarge.into());
            }
            if let Some(validate) = connection.validator {
                let wire_bytes = match validate.wire {
                    FrameWire::Binary => &mut binary_wire_bytes,
                    FrameWire::WebSocket => &mut websocket_wire_bytes,
                };
                if wire_bytes.is_none() {
                    *wire_bytes = Some(validate.call(&frame)?);
                }
            }
        }
        let mut busy = false;
        let mut live = false;
        let mut closed = false;
        let mut frame = Some(frame);
        let mut connections = connections.iter().peekable();
        while let Some(connection) = connections.next() {
            let wire_bytes = match connection.validator.map(|validator| validator.wire) {
                Some(FrameWire::Binary) => binary_wire_bytes.unwrap_or(payload_len),
                Some(FrameWire::WebSocket) => websocket_wire_bytes.unwrap_or(payload_len),
                None => payload_len,
            };
            let outbound = if connections.peek().is_none() {
                frame.take().expect("connection frame is available")
            } else {
                frame
                    .as_ref()
                    .expect("connection frame is available")
                    .clone()
            };
            match connection.sink.try_send(outbound, wire_bytes) {
                Ok(()) => live = true,
                Err(FrameSendError::Full) => {
                    live = true;
                    busy = true;
                }
                Err(FrameSendError::Closed) => closed = true,
            }
        }
        if closed {
            self.prune_closed(uid);
        }
        if !live {
            Err(Reject::NoRoute.into())
        } else if busy {
            Err(Reject::Busy.into())
        } else {
            Ok(())
        }
    }

    fn live_connections(&self, uid: &Uid) -> Result<ConnList, Reject> {
        self.shard(uid)
            .lock()
            .get(uid)
            .cloned()
            .ok_or(Reject::NoRoute)
    }

    fn prune_closed(&self, uid: &Uid) {
        let mut inner = self.shard(uid).lock();
        let Some(connections) = inner.get(uid).cloned() else {
            return;
        };
        let live: Vec<_> = connections
            .iter()
            .filter(|connection| !connection.sink.is_closed())
            .cloned()
            .collect();
        if live.is_empty() {
            inner.remove(uid);
        } else if live.len() != connections.len() {
            inner.insert(uid.clone(), Arc::from(live));
        }
    }

    pub fn empty_for(&self, uid: &Uid) -> bool {
        self.shard(uid)
            .lock()
            .get(uid)
            .map(|v| v.is_empty())
            .unwrap_or(true)
    }

    pub(crate) fn has_live(&self, uid: &Uid) -> bool {
        self.live_connections(uid).is_ok_and(|connections| {
            connections
                .iter()
                .any(|connection| !connection.sink.is_closed())
        })
    }

    pub fn uid_count(&self) -> usize {
        self.shards.iter().map(|shard| shard.lock().len()).sum()
    }

    pub(crate) fn clear(&self) {
        for shard in &self.shards {
            shard.lock().clear();
        }
    }

    fn shard(&self, uid: &Uid) -> &Mutex<HashMap<Uid, ConnList>> {
        let index = self.hash.hash_one(uid) as usize % self.shards.len();
        &self.shards[index]
    }
}

impl Default for ConnMap {
    fn default() -> Self {
        Self::new()
    }
}
