use super::*;

pub struct PresenceRuntime {
    pub fabric: FabricHandle,
    pub conns: ConnMap,
    pub(super) seq: AtomicU64,
    pub(super) change_revision: AtomicU64,
    pub(super) recovery_revision: AtomicU64,
    pub(super) mutation: Mutex<()>,
    pub(super) apply: Mutex<()>,
    pub(super) owner_versions: Mutex<HashMap<NodeId, OwnerVersion>>,
    pub(super) pending_syncs: Mutex<HashMap<NodeId, PendingSync>>,
    pub(super) lifecycle: AsyncMutex<()>,
    pub(super) drained: AtomicBool,
    pub(super) closed: AtomicBool,
    pub(super) close_notify: Arc<Notify>,
    pub(super) task: Mutex<Option<JoinHandle<()>>>,
}

impl PresenceRuntime {
    pub fn new(fabric: FabricHandle) -> Arc<Self> {
        let this = Self::managed(fabric);
        let runtime = this.clone();
        *this.task.lock() = Some(tokio::spawn(async move {
            runtime.run().await;
        }));
        this
    }

    pub fn managed(fabric: FabricHandle) -> Arc<Self> {
        let this = Arc::new(Self {
            fabric,
            conns: ConnMap::new(),
            seq: AtomicU64::new(0),
            change_revision: AtomicU64::new(1),
            recovery_revision: AtomicU64::new(0),
            mutation: Mutex::new(()),
            apply: Mutex::new(()),
            owner_versions: Mutex::new(HashMap::new()),
            pending_syncs: Mutex::new(HashMap::new()),
            lifecycle: AsyncMutex::new(()),
            drained: AtomicBool::new(false),
            closed: AtomicBool::new(false),
            close_notify: Arc::new(Notify::new()),
            task: Mutex::new(None),
        });
        let hook = {
            let runtime = Arc::downgrade(&this);
            move |uid: &Uid, kind: u16, tag: u128, bytes: Bytes| {
                let runtime = runtime.upgrade().ok_or(Reject::Closed)?;
                let frame = if kind == kxed_fabric::KIND_CONNECTION_EVENT {
                    ClientFrame::event(tag.to_le_bytes(), bytes)
                } else {
                    ClientFrame::decode(&bytes).map_err(|_| Reject::NoRoute)?
                };
                runtime.deliver_local(uid, frame)
            }
        };
        this.fabric.set_local_push(hook);
        this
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
        let payload = {
            let _mutation = self.mutation.lock();
            if self.closed.load(Ordering::Acquire) {
                return Err(Reject::Closed);
            }
            if let Some(current) = self.fabric.presence().get(&uid) {
                self.observe_sequence(current.seq);
            }
            let put = Put {
                uid: uid.clone(),
                node: self.fabric.local_id().0,
                generation: self.fabric.local_generation(),
                seq: self.next_sequence(),
            };
            let payload = postcard::to_allocvec(&put).map_err(|_| Reject::TooLarge)?;
            let route_uid = uid.clone();
            match validator {
                Some(validator) => {
                    self.conns
                        .bind_with_validation(uid, id, sink, max_payload, validator)
                }
                None => self.conns.bind_with_limit(uid, id, sink, max_payload),
            }
            if let Err(reject) = self.apply_put_value(put) {
                self.conns.unbind(&route_uid, id);
                return Err(reject);
            }
            self.change_revision.fetch_add(1, Ordering::Release);
            Bytes::from(payload)
        };
        self.publish_presence(KIND_PRESENCE_PUT, payload);
        Ok(())
    }

    pub fn unbind_user(&self, uid: &Uid, id: ConnId) -> Result<(), Reject> {
        if self.closed.load(Ordering::Acquire) {
            return Err(Reject::Closed);
        }
        let payload = {
            let _mutation = self.mutation.lock();
            if self.closed.load(Ordering::Acquire) {
                return Err(Reject::Closed);
            }
            if !self.conns.unbind(uid, id) {
                return Ok(());
            }
            let Some(entry) = self
                .fabric
                .presence()
                .get_owner(uid, self.fabric.local_id())
            else {
                return Ok(());
            };
            let evict = Evict {
                uid: uid.clone(),
                node: entry.node.0,
                generation: self.fabric.local_generation(),
                seq: self.next_sequence(),
            };
            let payload = postcard::to_allocvec(&evict).map_err(|_| Reject::TooLarge)?;
            self.apply_evict_value(evict)?;
            self.change_revision.fetch_add(1, Ordering::Release);
            Bytes::from(payload)
        };
        self.publish_presence(KIND_PRESENCE_EVICT, payload);
        Ok(())
    }

    pub fn push_bytes(&self, uid: &Uid, bytes: Bytes) -> Result<(), Reject> {
        if self.closed.load(Ordering::Acquire) {
            return Err(Reject::Closed);
        }
        self.fabric
            .tell(Dest::User(uid.clone()), KIND_CONNECTION_PUSH, bytes)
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
        if self.fabric.presence().get_owner(uid, local).is_none() || !self.conns.has_live(uid) {
            return Err(Reject::NoRoute);
        }
        Ok(())
    }

    pub fn validate_put(&self, env: &Envelope) -> Result<(), Reject> {
        let put = decode_put(&env.payload).ok_or(Reject::NoRoute)?;
        self.validate_source(env, put.node, put.generation)
    }

    pub fn validate_evict(&self, env: &Envelope) -> Result<(), Reject> {
        let evict = decode_evict(&env.payload).ok_or(Reject::NoRoute)?;
        self.validate_source(env, evict.node, evict.generation)
    }

    pub fn validate_sync(&self, env: &Envelope) -> Result<(), Reject> {
        let frame = decode_sync(&env.payload).ok_or(Reject::NoRoute)?;
        let (node, generation, count) = sync_identity(&frame);
        self.validate_source(env, node, generation)?;
        if count.is_some_and(|count| count > PRESENCE_OWNER_ROUTE_CAPACITY) {
            return Err(Reject::TooLarge);
        }
        Ok(())
    }

    pub fn apply_put(&self, env: &Envelope) -> Result<(), Reject> {
        let put = decode_put(&env.payload).ok_or(Reject::NoRoute)?;
        self.validate_source(env, put.node, put.generation)?;
        self.apply_put_value(put)
    }

    pub fn apply_evict(&self, env: &Envelope) -> Result<(), Reject> {
        let evict = decode_evict(&env.payload).ok_or(Reject::NoRoute)?;
        self.validate_source(env, evict.node, evict.generation)?;
        self.apply_evict_value(evict)
    }

    pub fn apply_sync(&self, env: &Envelope) -> Result<(), Reject> {
        let frame = decode_sync(&env.payload).ok_or(Reject::NoRoute)?;
        let (node, generation, count) = sync_identity(&frame);
        self.validate_source(env, node, generation)?;
        if count.is_some_and(|count| count > PRESENCE_OWNER_ROUTE_CAPACITY) {
            return Err(Reject::TooLarge);
        }
        self.apply_sync_frame(frame)
    }

    fn evict_local_if_current(&self, uid: &Uid) {
        let payload = {
            let _mutation = self.mutation.lock();
            if self.closed.load(Ordering::Acquire) || !self.conns.empty_for(uid) {
                return;
            }
            let Some(entry) = self
                .fabric
                .presence()
                .get_owner(uid, self.fabric.local_id())
            else {
                return;
            };
            let evict = Evict {
                uid: uid.clone(),
                node: entry.node.0,
                generation: self.fabric.local_generation(),
                seq: self.next_sequence(),
            };
            let Ok(payload) = postcard::to_allocvec(&evict) else {
                return;
            };
            if self.apply_evict_value(evict).is_err() {
                return;
            }
            self.change_revision.fetch_add(1, Ordering::Release);
            Bytes::from(payload)
        };
        self.publish_presence(KIND_PRESENCE_EVICT, payload);
    }

    fn publish_presence(&self, kind: u16, payload: Bytes) {
        let result = self.fabric.tell(
            Dest::Topic(TopicId(Bytes::from_static(PRESENCE_TOPIC))),
            kind,
            payload,
        );
        if let Err(error) = result {
            self.request_recovery();
            tracing::warn!(kind, ?error, "presence mutation requires reconciliation");
        }
    }

    fn validate_source(
        &self,
        env: &Envelope,
        claimed: u128,
        generation: u64,
    ) -> Result<(), Reject> {
        (env.source == Some(NodeId(claimed)) && env.source_generation == Some(generation))
            .then_some(())
            .ok_or(Reject::NoRoute)
    }
}

fn sync_identity(frame: &SyncFrame) -> (u128, u64, Option<u64>) {
    match frame {
        SyncFrame::Begin {
            node,
            generation,
            count,
            ..
        }
        | SyncFrame::End {
            node,
            generation,
            count,
            ..
        } => (*node, *generation, Some(*count)),
        SyncFrame::Entry {
            node, generation, ..
        }
        | SyncFrame::Empty {
            node, generation, ..
        } => (*node, *generation, None),
    }
}
