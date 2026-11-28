use super::*;
use crate::presence::tracking::TopicFrame;
use parking_lot::RwLock;
use std::collections::HashMap;

pub(super) struct NetworkMailbox {
    presence: RwLock<Weak<PresenceRuntime>>,
    drop_evict: AtomicBool,
    drop_entry: parking_lot::Mutex<Option<Uid>>,
    drop_topic_track: AtomicBool,
    topic_track_dropped: AtomicBool,
    refuse_sync: parking_lot::Mutex<Option<Reject>>,
    empty_refusals: AtomicU64,
    sync_begins: AtomicU64,
    sync_begins_from: parking_lot::Mutex<HashMap<u128, u64>>,
    members: RwLock<Option<Arc<dyn TopicMemberSource>>>,
}

impl NetworkMailbox {
    fn new() -> Arc<Self> {
        Arc::new(Self {
            members: RwLock::new(None),
            presence: RwLock::new(Weak::new()),
            drop_evict: AtomicBool::new(false),
            drop_entry: parking_lot::Mutex::new(None),
            drop_topic_track: AtomicBool::new(false),
            topic_track_dropped: AtomicBool::new(false),
            refuse_sync: parking_lot::Mutex::new(None),
            empty_refusals: AtomicU64::new(0),
            sync_begins: AtomicU64::new(0),
            sync_begins_from: parking_lot::Mutex::new(HashMap::new()),
        })
    }

    fn set_presence(&self, presence: &Arc<PresenceRuntime>) {
        *self.presence.write() = Arc::downgrade(presence);
    }

    pub(super) fn serve_topic_members(&self, source: Arc<dyn TopicMemberSource>) {
        *self.members.write() = Some(source);
    }

    pub(super) fn drop_next_evict(&self) {
        self.drop_evict.store(true, Ordering::Release);
    }

    pub(super) fn drop_next_sync_entry_for(&self, uid: Uid) {
        *self.drop_entry.lock() = Some(uid);
    }

    pub(super) fn sync_entry_dropped(&self) -> bool {
        self.drop_entry.lock().is_none()
    }

    /// 丢掉下一帧成员跟踪的增量 Track，模拟它没有送达。
    pub(super) fn drop_next_topic_track(&self) {
        self.drop_topic_track.store(true, Ordering::Release);
    }

    pub(super) fn topic_track_dropped(&self) -> bool {
        self.topic_track_dropped.load(Ordering::Acquire)
    }

    /// 拒收过的最终 Empty 帧数。
    pub(super) fn empty_refusals(&self) -> u64 {
        self.empty_refusals.load(Ordering::Acquire)
    }

    /// 之后到达的快照帧（含最终 Empty）一律回 `reject`：Busy 模拟活着却持续拒收的对端，Closed 模拟入站已关、正在退出的对端。
    pub(super) fn refuse_sync_frames(&self, reject: Reject) {
        *self.refuse_sync.lock() = Some(reject);
    }

    pub(super) fn sync_begins(&self) -> u64 {
        self.sync_begins.load(Ordering::Acquire)
    }

    pub(super) fn sync_begins_from(&self, owner: NodeId) -> u64 {
        self.sync_begins_from
            .lock()
            .get(&owner.0)
            .copied()
            .unwrap_or(0)
    }

    /// 返回时 owner 刚向本机发出一轮快照，它的下一轮周期全量至少在 5 秒之后，断言窗口从这里起算才不会撞上周期全量。
    pub(super) async fn align_to_next_sync_from(&self, owner: NodeId) -> u64 {
        let seen = self.sync_begins_from(owner);
        tokio::time::timeout(EVENT_LIMIT, async {
            while self.sync_begins_from(owner) == seen {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .expect("the owner never sent its next snapshot");
        self.sync_begins_from(owner)
    }

    fn apply_presence(
        &self,
        presence: &PresenceRuntime,
        envelope: &Envelope,
    ) -> Result<(), Reject> {
        match envelope.kind {
            KIND_PRESENCE_PUT => presence.apply_put(envelope),
            KIND_PRESENCE_EVICT if self.drop_evict.swap(false, Ordering::AcqRel) => Ok(()),
            KIND_PRESENCE_EVICT => presence.apply_evict(envelope),
            _ if self.refuse_sync.lock().is_some() => {
                if let Ok(SyncFrame::Empty { .. }) = postcard::from_bytes(&envelope.payload) {
                    self.empty_refusals.fetch_add(1, Ordering::AcqRel);
                }
                Err(self.refuse_sync.lock().unwrap_or(Reject::Busy))
            }
            _ => {
                match postcard::from_bytes::<SyncFrame>(&envelope.payload) {
                    Ok(SyncFrame::Begin { node, .. }) => {
                        self.sync_begins.fetch_add(1, Ordering::Relaxed);
                        *self.sync_begins_from.lock().entry(node).or_default() += 1;
                    }
                    Ok(SyncFrame::Entry { uid, .. }) => {
                        let mut target = self.drop_entry.lock();
                        if target.as_ref() == Some(&uid) {
                            *target = None;
                            return Ok(());
                        }
                    }
                    Ok(SyncFrame::Topic(TopicFrame::Track { .. }))
                        if self.drop_topic_track.swap(false, Ordering::AcqRel) =>
                    {
                        self.topic_track_dropped.store(true, Ordering::Release);
                        return Ok(());
                    }
                    _ => {}
                }
                presence.apply_sync(envelope)
            }
        }
    }
}

/// 与 `PresenceHandler` 一致：远端 Presence 控制帧在准入时 apply，End 的 Ack 反映快照是否完整。
impl MailboxHandler for NetworkMailbox {
    fn admit_envelope(&self, mode: InboundMode, envelope: &mut Envelope) -> Result<(), Reject> {
        let presence_kind = matches!(
            envelope.kind,
            KIND_PRESENCE_PUT | KIND_PRESENCE_EVICT | KIND_PRESENCE_SYNC
        );
        if !presence_kind || !matches!(mode, InboundMode::RemoteTell) {
            return self.admit(mode, envelope);
        }
        let presence = self.presence.read().upgrade().ok_or(Reject::Closed)?;
        self.apply_presence(&presence, envelope)?;
        envelope.route_applied = true;
        Ok(())
    }

    fn admit(&self, _mode: InboundMode, envelope: &Envelope) -> Result<(), Reject> {
        if envelope.kind != KIND_CONNECTION_PUSH {
            return Ok(());
        }
        let Dest::User(uid) = &envelope.dest else {
            return Err(Reject::NoRoute);
        };
        self.presence
            .read()
            .upgrade()
            .ok_or(Reject::Closed)?
            .validate_local_delivery(uid)
    }

    fn on_tell(&self, envelope: Envelope) {
        let Some(presence) = self.presence.read().upgrade() else {
            return;
        };
        match envelope.kind {
            KIND_PRESENCE_PUT | KIND_PRESENCE_EVICT | KIND_PRESENCE_SYNC => {
                if !envelope.route_applied {
                    self.apply_presence(&presence, &envelope)
                        .expect("valid Presence control frame");
                }
            }
            KIND_CONNECTION_PUSH => {
                if let (Dest::User(uid), Ok(frame)) =
                    (&envelope.dest, ClientFrame::decode(&envelope.payload))
                {
                    let _ = presence.deliver_local(uid, frame);
                }
            }
            _ => {}
        }
    }

    fn on_ask(
        &self,
        envelope: Envelope,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<Bytes, AskHandlerError>> + Send>>
    {
        let source = self.members.read().clone();
        let presence = self.presence.read().upgrade();
        if let (TOPIC_MEMBERS_KIND, Some(source), Some(presence)) =
            (envelope.kind, source, presence)
        {
            let answer = presence.answer_topic_members(&envelope.payload, source.as_ref());
            return Box::pin(async move { answer });
        }
        Box::pin(async move { Ok(envelope.payload) })
    }
}

pub(super) async fn boot_network_presence(
    config: FabricSettings,
) -> (FabricHandle, Arc<PresenceRuntime>, Arc<NetworkMailbox>) {
    boot_with(config, PresenceRuntime::new).await
}

/// 不启动 reconcile，丢掉的增量广播不会被周期快照补上。
pub(super) async fn boot_network_presence_without_reconcile(
    config: FabricSettings,
) -> (FabricHandle, Arc<PresenceRuntime>, Arc<NetworkMailbox>) {
    boot_with(config, PresenceRuntime::managed).await
}

/// 新 session 的 outbound credit 从 0 开始，对端授予初始 credit 之前 tell 同步返回 Busy；断言首帧结果或不靠 reconcile 补发的测试要等两个方向都拿到 credit，并看到对端 accepting，否则无 route 的 `Dest::User` 回退扇出会被同步前的 accepting=false 判成 Busy。
pub(super) async fn wait_pair_ready(a: &FabricHandle, b: &FabricHandle) {
    let ready = |from: &FabricHandle, to: &FabricHandle| {
        from.session_count() == 1
            && from.live_nodes().contains(&to.local_id())
            && from.outbound_credit(to.local_id()) > 0
            && from.is_peer_accepting(to.local_id())
    };
    tokio::time::timeout(EVENT_LIMIT, async {
        while !ready(a, b) || !ready(b, a) {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("Fabric pair did not converge");
}

pub(super) fn metric(presence: &PresenceRuntime, series: &str) -> u64 {
    presence
        .render_metrics()
        .lines()
        .find_map(|line| line.strip_prefix(series)?.strip_prefix(' ')?.parse().ok())
        .unwrap_or_else(|| panic!("missing series {series}"))
}

/// 每个 owner 都向其余节点各完成过一轮快照；启动期没有 mutation，完成计数不会混进 recovery 轮次。
pub(super) async fn wait_initial_snapshots(presences: &[&Arc<PresenceRuntime>]) {
    let peers = presences.len() as u64 - 1;
    tokio::time::timeout(EVENT_LIMIT, async {
        while presences
            .iter()
            .any(|presence| metric(presence, "kxed_presence_sync_complete_total") < peers)
        {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("the initial snapshots never completed");
}

/// 增量投递与 reconcile tick 的修复必须早于周期全量才算成立，上界取两个周期的几何中点。
pub(super) fn before_full_sync() -> Duration {
    kxed_core::testing::geometric_midpoint(
        crate::presence::types::RECONCILE_INTERVAL,
        crate::presence::types::FULL_SYNC_INTERVAL,
    )
}

async fn boot_with(
    config: FabricSettings,
    runtime: fn(FabricHandle) -> Result<Arc<PresenceRuntime>, PresenceStartError>,
) -> (FabricHandle, Arc<PresenceRuntime>, Arc<NetworkMailbox>) {
    let mailbox = NetworkMailbox::new();
    let fabric = FabricHandle::boot(config, mailbox.clone()).await.unwrap();
    let presence = runtime(fabric.clone()).unwrap();
    mailbox.set_presence(&presence);
    (fabric, presence, mailbox)
}
