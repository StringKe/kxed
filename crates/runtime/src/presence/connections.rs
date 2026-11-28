use crate::fabric::{ConnId, Reject, Uid};
use crate::presence::frame::{
    ClientFrame, FrameDeliveryError, FrameSendError, FrameSink, FrameValidator, FrameWire,
};
use crate::presence::types::{ConnEntry, ConnList, CONNECTION_SHARDS};
use parking_lot::Mutex;
use std::collections::{hash_map::RandomState, HashMap};
use std::hash::BuildHasher;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

pub struct ConnMap {
    shards: Box<[Mutex<HashMap<Uid, ConnList>>]>,
    hash: RandomState,
    next: AtomicU64,
    wire_drops: AtomicU64,
}

impl ConnMap {
    pub fn new() -> Self {
        Self {
            shards: (0..CONNECTION_SHARDS)
                .map(|_| Mutex::new(HashMap::new()))
                .collect(),
            hash: RandomState::new(),
            next: AtomicU64::new(1),
            wire_drops: AtomicU64::new(0),
        }
    }

    /// 同一 uid 上因该 wire 无法表示这一帧而被单独跳过的 sink 次数。
    pub fn wire_drop_total(&self) -> u64 {
        self.wire_drops.load(Ordering::Relaxed)
    }

    pub fn alloc(&self) -> ConnId {
        ConnId(self.next.fetch_add(1, Ordering::Relaxed))
    }

    pub(crate) fn bind_with_limit<S>(&self, uid: Uid, id: ConnId, sink: S, max_payload: usize)
    where
        S: FrameSink + 'static,
    {
        self.bind_entry(uid, id, Arc::new(sink), max_payload, None);
    }

    pub(crate) fn bind_with_validation<S>(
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

    pub(crate) fn unbind(&self, uid: &Uid, id: ConnId) -> bool {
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

    /// 单登录抢占的移除入口：在 shard 锁内摘掉该 uid 除 `keep` 之外的全部连接并交还它们的 sink，关闭动作留给调用方在锁外执行，避免 sink 的 close 反向进入 Presence 状态。
    pub(crate) fn take_preempted(
        &self,
        uid: &Uid,
        keep: Option<ConnId>,
    ) -> Vec<Arc<dyn FrameSink>> {
        let mut inner = self.shard(uid).lock();
        let Some(current) = inner.get(uid).cloned() else {
            return Vec::new();
        };
        let (kept, taken): (Vec<_>, Vec<_>) = current
            .iter()
            .cloned()
            .partition(|connection| Some(connection.id) == keep);
        if taken.is_empty() {
            return Vec::new();
        }
        if kept.is_empty() {
            inner.remove(uid);
        } else {
            inner.insert(uid.clone(), Arc::from(kept));
        }
        taken
            .into_iter()
            .map(|connection| connection.sink)
            .collect()
    }

    /// 强制断开只关闭 sink，不摘登记：连接收尾的 unbind 照常发 Evict，路由不会残留。
    pub(crate) fn sinks_of(&self, uid: &Uid) -> Vec<Arc<dyn FrameSink>> {
        self.live_connections(uid).map_or_else(
            |_| Vec::new(),
            |connections| {
                connections
                    .iter()
                    .map(|connection| connection.sink.clone())
                    .collect()
            },
        )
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
        let mut binary = None;
        let mut websocket = None;
        let mut busy = false;
        let mut live = false;
        let mut closed = false;
        let mut rejected = None;
        let mut frame = Some(frame);
        // WebSocket JSON 是共享帧的一部分，必须在第一次 byte 预留之前渲染；binary sink 先到时租约只覆盖 body，之后渲染的 JSON 会永久逃出 process outbound 预算。
        if let Some(validate) = connections.iter().find_map(|connection| {
            connection
                .validator
                .filter(|validator| matches!(validator.wire, FrameWire::WebSocket))
        }) {
            websocket = Some(validate.call(frame.as_ref().expect("connection frame is available")));
        }
        let mut connections = connections.iter().peekable();
        while let Some(connection) = connections.next() {
            let source = frame.as_ref().expect("connection frame is available");
            let wire_bytes =
                admit_wire(connection, source, payload_len, &mut binary, &mut websocket);
            // 一条 sink 无法表示这一帧时只跳过它，其余 wire 照常投递。
            let wire_bytes = match wire_bytes {
                Ok(wire_bytes) => wire_bytes,
                Err(error) => {
                    self.wire_drops.fetch_add(1, Ordering::Relaxed);
                    rejected = Some(error);
                    continue;
                }
            };
            let outbound = if connections.peek().is_none() {
                frame.take().expect("connection frame is available")
            } else {
                source.clone()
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
        // termination 窗口里的连接仍持有 Presence 绑定，由连接收尾的 unbind 摘除；这里提前摘会让路由在 writer 写完之前消失。
        match (rejected, live, busy) {
            (Some(error), _, _) => Err(error),
            (None, false, _) if closed => Err(Reject::Closed.into()),
            (None, false, _) => Err(Reject::NoRoute.into()),
            (None, true, true) => Err(Reject::Busy.into()),
            (None, true, false) => Ok(()),
        }
    }

    fn live_connections(&self, uid: &Uid) -> Result<ConnList, Reject> {
        self.shard(uid)
            .lock()
            .get(uid)
            .cloned()
            .ok_or(Reject::NoRoute)
    }

    pub fn is_empty_for(&self, uid: &Uid) -> bool {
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

    pub(crate) fn live_uids(&self) -> Vec<Uid> {
        let mut uids = Vec::new();
        for shard in self.shards.iter() {
            uids.extend(
                shard
                    .lock()
                    .iter()
                    .filter(|(_, connections)| {
                        connections
                            .iter()
                            .any(|connection| !connection.sink.is_closed())
                    })
                    .map(|(uid, _)| uid.clone()),
            );
        }
        uids
    }

    /// 只计至少有一条未关闭连接的 uid，termination 窗口里的连接不算在线。
    pub(crate) fn live_uid_count(&self) -> usize {
        self.shards
            .iter()
            .map(|shard| {
                shard
                    .lock()
                    .values()
                    .filter(|connections| {
                        connections
                            .iter()
                            .any(|connection| !connection.sink.is_closed())
                    })
                    .count()
            })
            .sum()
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

/// 每种 wire 的校验结果只算一次并被同 uid 的其余 sink 复用。
fn admit_wire(
    connection: &ConnEntry,
    frame: &ClientFrame,
    payload_len: usize,
    binary: &mut Option<Result<usize, FrameDeliveryError>>,
    websocket: &mut Option<Result<usize, FrameDeliveryError>>,
) -> Result<usize, FrameDeliveryError> {
    if payload_len > connection.max_payload {
        return Err(Reject::TooLarge.into());
    }
    let Some(validate) = connection.validator else {
        return Ok(payload_len);
    };
    let cached = match validate.wire {
        FrameWire::Binary => binary,
        FrameWire::WebSocket => websocket,
    };
    *cached.get_or_insert_with(|| validate.call(frame))
}
