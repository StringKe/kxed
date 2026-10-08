use super::{reconcile_loop, OwnerVersion, Preempted, Publication, SyncHealth};
use crate::connections::ConnMap;
use crate::frame::{ClientFrame, FrameDeliveryError, FrameSink, FrameValidator};
use crate::types::{
    Evict, PendingSync, PresenceStartError, Put, DEFAULT_OWNER_ROUTES, MAX_UID_BYTES,
    PRESENCE_TOPIC,
};
use bytes::Bytes;
use kxed_fabric::{
    ConnId, FabricHandle, NodeId, Reject, TopicId, Uid, KIND_CONNECTION_PUSH, KIND_PRESENCE_EVICT,
    KIND_PRESENCE_PUT, MAX_PAYLOAD,
};
use parking_lot::{Mutex, MutexGuard};
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, OnceLock, Weak};
use tokio::sync::{Mutex as AsyncMutex, Notify};
use tokio::task::JoinHandle;

pub struct PresenceRuntime {
    pub fabric: FabricHandle,
    pub conns: ConnMap,
    pub(super) seq: AtomicU64,
    pub(super) recovery_revision: AtomicU64,
    pub(super) recovery_peers: Mutex<HashSet<NodeId>>,
    pub(super) mutation: Mutex<()>,
    pub(super) apply: Mutex<()>,
    pub(super) owner_versions: Mutex<HashMap<NodeId, OwnerVersion>>,
    pub(super) pending_syncs: Mutex<HashMap<NodeId, PendingSync>>,
    pub(super) drained_peers: Mutex<HashMap<NodeId, u64>>,
    pub(super) lifecycle: AsyncMutex<()>,
    pub(super) shutdown_owner: AsyncMutex<()>,
    pub(super) drained: AtomicBool,
    pub(super) closed: AtomicBool,
    pub(super) close_notify: Arc<Notify>,
    pub(super) task: Mutex<Option<JoinHandle<()>>>,
    pub(super) single_connection: AtomicBool,
    pub(super) max_owner_routes: AtomicU64,
    pub(super) sync_health: SyncHealth,
    pub(crate) displaced: Mutex<HashSet<Uid>>,
    pub(super) displaced_overflow: AtomicBool,
    pub(crate) member_queries: tokio::sync::Semaphore,
    #[cfg(test)]
    pub(crate) after_local_bind: Mutex<Option<Box<dyn FnOnce() + Send>>>,
    #[cfg(test)]
    pub(crate) wall_offset_millis: AtomicU64,
}

impl PresenceRuntime {
    pub fn new(fabric: FabricHandle) -> Result<Arc<Self>, PresenceStartError> {
        let this = Self::managed(fabric)?;
        let runtime = this.clone();
        *this.task.lock() = Some(tokio::spawn(async move {
            runtime.run().await;
        }));
        Ok(this)
    }

    /// 出口先于 runtime 安装：安装失败时没有半构造的 runtime，其 Drop 不会清掉在役 runtime 的本机路由。
    pub fn managed(fabric: FabricHandle) -> Result<Arc<Self>, PresenceStartError> {
        let target = Arc::new(OnceLock::<Weak<Self>>::new());
        let hook = {
            let target = target.clone();
            move |uid: &Uid, kind: u16, tag: u128, bytes: Bytes| {
                let runtime = target.get().and_then(Weak::upgrade).ok_or(Reject::Closed)?;
                let frame = if kind == kxed_fabric::KIND_CONNECTION_EVENT {
                    ClientFrame::event(tag.to_le_bytes(), bytes)
                } else {
                    ClientFrame::decode(&bytes).map_err(|_| Reject::NoRoute)?
                };
                runtime.deliver_local(uid, frame)
            }
        };
        fabric
            .set_local_push(hook)
            .map_err(|_| PresenceStartError::FabricInUse)?;
        let this = Arc::new(Self {
            fabric,
            conns: ConnMap::new(),
            seq: AtomicU64::new(0),
            recovery_revision: AtomicU64::new(0),
            recovery_peers: Mutex::new(HashSet::new()),
            mutation: Mutex::new(()),
            apply: Mutex::new(()),
            owner_versions: Mutex::new(HashMap::new()),
            pending_syncs: Mutex::new(HashMap::new()),
            drained_peers: Mutex::new(HashMap::new()),
            lifecycle: AsyncMutex::new(()),
            shutdown_owner: AsyncMutex::new(()),
            drained: AtomicBool::new(false),
            closed: AtomicBool::new(false),
            close_notify: Arc::new(Notify::new()),
            task: Mutex::new(None),
            single_connection: AtomicBool::new(false),
            max_owner_routes: AtomicU64::new(DEFAULT_OWNER_ROUTES),
            sync_health: SyncHealth::default(),
            displaced: Mutex::new(HashSet::new()),
            displaced_overflow: AtomicBool::new(false),
            member_queries: tokio::sync::Semaphore::new(
                crate::members::MAX_CONCURRENT_TOPIC_MEMBER_QUERIES,
            ),
            #[cfg(test)]
            after_local_bind: Mutex::new(None),
            #[cfg(test)]
            wall_offset_millis: AtomicU64::new(0),
        });
        target
            .set(Arc::downgrade(&this))
            .expect("fresh local push target");
        Ok(this)
    }

    pub async fn run(self: Arc<Self>) {
        let runtime = Arc::downgrade(&self);
        let close_notify = self.close_notify.clone();
        drop(self);
        reconcile_loop(runtime, close_notify).await;
    }

    pub fn begin_shutdown(&self) {
        let _mutation = self.mutation.lock();
        self.closed.store(true, Ordering::Release);
        self.close_notify.notify_waiters();
    }

    pub fn bind_user<S>(&self, uid: Uid, id: ConnId, sink: S) -> Result<(), Reject>
    where
        S: FrameSink + 'static,
    {
        self.bind_user_with_limit(uid, id, sink, MAX_PAYLOAD)
    }

    pub fn bind_user_with_limit<S>(
        &self,
        uid: Uid,
        id: ConnId,
        sink: S,
        max_payload: usize,
    ) -> Result<(), Reject>
    where
        S: FrameSink + 'static,
    {
        self.bind_user_inner(uid, id, sink, max_payload, None)
    }

    pub fn bind_user_with_validation<S>(
        &self,
        uid: Uid,
        id: ConnId,
        sink: S,
        max_payload: usize,
        validator: FrameValidator,
    ) -> Result<(), Reject>
    where
        S: FrameSink + 'static,
    {
        self.bind_user_inner(uid, id, sink, max_payload, Some(validator))
    }

    fn bind_user_inner<S>(
        &self,
        uid: Uid,
        id: ConnId,
        sink: S,
        max_payload: usize,
        validator: Option<FrameValidator>,
    ) -> Result<(), Reject>
    where
        S: FrameSink + 'static,
    {
        if self.closed.load(Ordering::Acquire) {
            return Err(Reject::Closed);
        }
        if uid.0.len() > MAX_UID_BYTES {
            return Err(Reject::TooLarge);
        }
        let (preempted, bound, published) = {
            let mutation = self.mutation.lock();
            if self.closed.load(Ordering::Acquire) {
                return Err(Reject::Closed);
            }
            let apply = self.apply.lock();
            if self.owner_routes_full(&uid) {
                return Err(Reject::Busy);
            }
            if let Some(current) = self.fabric.presence().get(&uid) {
                self.observe_sequence(current.seq);
            }
            let put = self.local_put(uid.clone());
            let payload = postcard::to_allocvec(&put).map_err(|_| Reject::TooLarge)?;
            let route_uid = uid.clone();
            match validator {
                Some(validator) => {
                    self.conns
                        .bind_with_validation(uid, id, sink, max_payload, validator)
                }
                None => self.conns.bind_with_limit(uid, id, sink, max_payload),
            }
            #[cfg(test)]
            if let Some(hook) = self.after_local_bind.lock().take() {
                hook();
            }
            let bound = self.apply_put_under(&apply, put);
            // put 被拒时新连接不成立，旧连接必须原样保留，所以抢占放在 put 提交之后。
            let preempted = match &bound {
                Ok(_) => self.preempt_local(&route_uid, Some(id)),
                Err(_) => {
                    self.conns.unbind(&route_uid, id);
                    Preempted::default()
                }
            };
            drop(apply);
            let published = bound
                .is_ok()
                .then(|| self.publish_presence(&mutation, KIND_PRESENCE_PUT, Bytes::from(payload)));
            (preempted, bound, published)
        };
        if let Some(published) = published {
            published.settle(self);
        }
        preempted.close();
        bound?.close();
        Ok(())
    }

    pub fn unbind_user(&self, uid: &Uid, id: ConnId) -> Result<(), Reject> {
        if self.closed.load(Ordering::Acquire) {
            return Err(Reject::Closed);
        }
        let mutation = self.mutation.lock();
        if self.closed.load(Ordering::Acquire) {
            return Err(Reject::Closed);
        }
        if !self.conns.unbind(uid, id) {
            return Ok(());
        }
        let published = self.evict_local_owner(&mutation, uid);
        drop(mutation);
        published?.settle(self);
        Ok(())
    }

    /// 已知 owner 时只入队、不等确认；route 为空的收敛期候选未确认时返回 `Unconfirmed`：帧可能已送达，调用方不能自动重发。
    pub async fn push_bytes(&self, uid: &Uid, bytes: Bytes) -> Result<(), kxed_core::PushError> {
        if self.closed.load(Ordering::Acquire) {
            return Err(Reject::Closed.into());
        }
        self.fabric
            .push_user(uid.clone(), KIND_CONNECTION_PUSH, [0; 16], bytes)
            .await
            .map_err(crate::push_error)
    }

    pub fn deliver_local(&self, uid: &Uid, frame: ClientFrame) -> Result<(), Reject> {
        if self.closed.load(Ordering::Acquire) {
            return Err(Reject::Closed);
        }
        let result = self.conns.send_all_detailed(uid, frame);
        if result == Err(FrameDeliveryError::Reject(Reject::NoRoute)) {
            self.evict_local_if_current(uid);
        }
        result.map_err(FrameDeliveryError::reject)
    }

    #[doc(hidden)]
    pub fn validate_local_delivery(&self, uid: &Uid) -> Result<(), Reject> {
        if self.closed.load(Ordering::Acquire) {
            return Err(Reject::Closed);
        }
        let local = self.fabric.local_id();
        if self.fabric.presence().get_owner(uid, local).is_none() || self.conns.empty_for(uid) {
            return Err(Reject::NoRoute);
        }
        if !self.conns.has_live(uid) {
            return Err(Reject::Closed);
        }
        Ok(())
    }

    /// 推给离线 uid 的 NoRoute 是常态，先无锁排除，避免群发时与 bind/unbind 串行争用 mutation 锁。
    fn evict_local_if_current(&self, uid: &Uid) {
        let local = self.fabric.local_id();
        if self.fabric.presence().get_owner(uid, local).is_none() || !self.conns.empty_for(uid) {
            return;
        }
        let mutation = self.mutation.lock();
        if self.closed.load(Ordering::Acquire) || !self.conns.empty_for(uid) {
            return;
        }
        let published = self.evict_local_owner(&mutation, uid);
        drop(mutation);
        if let Ok(published) = published {
            published.settle(self);
        }
    }

    fn evict_local_owner(
        &self,
        mutation: &MutexGuard<'_, ()>,
        uid: &Uid,
    ) -> Result<Publication, Reject> {
        let Some(entry) = self
            .fabric
            .presence()
            .get_owner(uid, self.fabric.local_id())
        else {
            return Ok(Publication::Delivered);
        };
        let evict = Evict {
            uid: uid.clone(),
            node: entry.node.0,
            generation: self.fabric.local_generation(),
            seq: self.next_sequence(),
        };
        let payload = postcard::to_allocvec(&evict).map_err(|_| Reject::TooLarge)?;
        self.apply_evict_value(evict)?;
        Ok(self.publish_presence(mutation, KIND_PRESENCE_EVICT, Bytes::from(payload)))
    }

    pub(super) fn local_put(&self, uid: Uid) -> Put {
        Put {
            uid,
            node: self.fabric.local_id().0,
            generation: self.fabric.local_generation(),
            seq: self.next_sequence(),
        }
    }

    /// 接收端按节点丢弃不大于已见 revision 的 seq，所以发布与 seq 分配必须在同一次 mutation 锁内：
    /// 锁外发布时先分配的 seq 可能晚入出站队列，被对端静默丢弃到下一轮全量快照。
    /// 只有部分对端没入队时 topic tell 仍是 Ok，结局交给调用方在释放锁后只为漏投的对端请求权威快照。
    pub(super) fn publish_presence(
        &self,
        _mutation: &MutexGuard<'_, ()>,
        kind: u16,
        payload: Bytes,
    ) -> Publication {
        match self.fabric.tell_topic_missed(
            TopicId(Bytes::from_static(PRESENCE_TOPIC)),
            kind,
            payload,
        ) {
            Ok(missed) if missed.is_empty() => Publication::Delivered,
            Ok(missed) => Publication::Missed { kind, missed },
            Err(reject) => Publication::Rejected { kind, reject },
        }
    }
}
