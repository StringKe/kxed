//! 放置视图指纹的定向推送与新鲜度记账：gossip kv 副本没有时效上界，
//! 落后进程能用陈旧副本凑满一个 quorum，领先进程同时用新副本凑满另一个，
//! 两个「多数派」失去交集，各自在不同候选集上算 HRW，产生双 owner。

use super::silence::SilenceLedger;
use crate::handle::*;

/// 推送间隔是 mesh tick（100ms），TTL 留 30 次机会：正常抖动、一次 Busy 或一轮
/// GC 都不会把稳定集群打成 degraded，连续 3 秒收不到才算这条 TCP 面失联。
pub const PLACEMENT_PROBE_TTL: Duration = Duration::from_secs(3);
/// 探针就挂在 mesh tick 上推送，所以间隔取同一个常量而不是复制字面量。跳过接管握手
/// 的放置面要用它给 TTL 加一格余量：一个 gossip 滞后的前任最迟在「最后一次收到探针 +
/// TTL」被打成 degraded，而那次探针本身可以晚到一整个推送间隔。
pub const PLACEMENT_PROBE_INTERVAL: Duration = mesh::MESH_TICK;
/// 连续这么久收不到对端探针就判定这条 TCP 面已死。取值远大于 TTL：TTL 只让放置
/// 面暂时 degraded，拆连接必须留足够余量给一次 GC、一段 Busy 和一次 gossip 抖动。
pub(in crate::handle) const PLACEMENT_PROBE_SILENCE: Duration = Duration::from_secs(15);
const PROBE_PAYLOAD_LEN: usize = 8;

#[derive(Default)]
pub(in crate::handle) struct PlacementProbes {
    entries: Mutex<HashMap<NodeId, (u64, tokio::time::Instant)>>,
    pub(super) silence: SilenceLedger,
}

impl PlacementProbes {
    fn record(&self, node: NodeId, digest: u64) {
        self.entries
            .lock()
            .insert(node, (digest, tokio::time::Instant::now()));
        self.silence.probe(node);
    }

    pub(in crate::handle) fn agrees(&self, node: NodeId, view: u64) -> bool {
        self.entries
            .lock()
            .get(&node)
            .is_some_and(|(digest, at)| *digest == view && at.elapsed() <= PLACEMENT_PROBE_TTL)
    }

    /// 不看指纹是否一致，只看 TTL 内有没有探针到达。
    fn silent_among(&self, members: &MembershipProjection) -> usize {
        let entries = self.entries.lock();
        members
            .keys()
            .filter(|node| {
                !entries
                    .get(*node)
                    .is_some_and(|(_, at)| at.elapsed() <= PLACEMENT_PROBE_TTL)
            })
            .count()
    }

    /// 只保留仍在 membership 投影里的对端，已离开的条目不会累积。
    pub(in crate::handle) fn retain_members(&self, members: &MembershipProjection) {
        self.entries
            .lock()
            .retain(|node, _| members.contains_key(node));
    }

    /// 摘掉并返回沉默过久的对端。必须摘掉而不是只读：留着会让重建的 session
    /// 在下一个 tick 因为同一条陈旧记录再次被判死，退化成永不收敛的重连风暴。
    fn take_silent(&self) -> Vec<NodeId> {
        let mut entries = self.entries.lock();
        let silent: Vec<NodeId> = entries
            .iter()
            .filter(|(_, (_, at))| at.elapsed() > PLACEMENT_PROBE_SILENCE)
            .map(|(node, _)| *node)
            .collect();
        for node in &silent {
            entries.remove(node);
        }
        silent
    }
}

impl FabricHandle {
    /// mesh loop 每 tick 调用：把本机指纹推给每条 session。失败不清除对端旧条目，
    /// 让它按 TTL 自然过期，一次 Busy 不至于立刻把放置面打成 degraded。
    pub(in crate::handle) fn publish_placement_view(&self, members: &MembershipProjection) {
        self.inner.placement_probes.retain_members(members);
        if members.is_empty() {
            return;
        }
        let payload = Bytes::copy_from_slice(&self.local_projection_digest().to_le_bytes());
        for peer in members.values() {
            let envelope = Envelope {
                id: self.next_id(),
                corr: 0,
                kind: KIND_PLACEMENT_VIEW,
                dest: Dest::Node(peer.id),
                payload: payload.clone(),
                want_ack: false,
                source: Some(self.inner.local_id),
                source_generation: Some(self.inner.generation),
                route_applied: true,
            };
            if let Ok(parts) = EnvelopeParts::plain(envelope) {
                let _ = self.remote_enqueue_parts(peer.id, parts);
            }
        }
    }

    /// 静默黑洞的 TCP 面不产生任何事件：UDP gossip 仍把对端算作 live，HRW 继续
    /// 把约 1/N 的实体判给一个再也送不到的进程。探针每 tick 一帧，长时间收不到
    /// 就主动拆掉这条 session，交给 mesh 下一个 tick 重新 dial。
    pub(in crate::handle) fn reap_silent_sessions(&self) {
        for node in self.inner.placement_probes.take_silent() {
            let session = self.inner.sessions.lock().get(&node).cloned();
            let Some(session) = session.filter(|session| !session.is_closed()) else {
                continue;
            };
            self.inner
                .metrics
                .silent_session_reaped
                .fetch_add(1, Ordering::Relaxed);
            tracing::warn!(
                peer = %node,
                "no placement probe from the peer; closing the silent Fabric session"
            );
            session.close();
        }
    }

    /// TCP 面收不到探针的成员要沉默满 `PLACEMENT_PROBE_SILENCE` 并被 quorum 报告才退出候选集，
    /// 在此之前仍会被 HRW 选为 owner，本机放置面却不因它 degraded，这个数是这段时间唯一的信号。
    pub(in crate::handle) fn record_silent_peers(&self, members: &MembershipProjection) {
        let silent = self.inner.placement_probes.silent_among(members);
        self.inner
            .metrics
            .placement_silent_peers
            .store(silent as u64, Ordering::Relaxed);
    }

    #[cfg(test)]
    pub(crate) fn record_test_placement_view(&self, node: NodeId, digest: u64) {
        self.inner.placement_probes.record(node, digest);
    }
}

/// 把 `KIND_PLACEMENT_VIEW` 在进入应用 mailbox 之前截下来。放置探针是 Fabric
/// 自己的控制面，facade 的 handler 既不认识它也不该为它注册路由。
pub(in crate::handle) struct PlacementProbeHandler {
    probes: Arc<PlacementProbes>,
    inner: Arc<dyn MailboxHandler>,
}

impl PlacementProbeHandler {
    pub(in crate::handle) fn new(
        probes: Arc<PlacementProbes>,
        inner: Arc<dyn MailboxHandler>,
    ) -> Self {
        Self { probes, inner }
    }

    /// 只认 reader 写进 envelope 的 session peer。让帧自己声明来源等于把
    /// agreement 交给任意一个已握手对端伪造，正是这条探针要堵的洞。
    fn absorb(&self, env: &Envelope) {
        let Some(node) = env.source else {
            return;
        };
        let Ok(digest) = <[u8; PROBE_PAYLOAD_LEN]>::try_from(env.payload.as_ref()) else {
            return;
        };
        self.probes.record(node, u64::from_le_bytes(digest));
    }
}

impl MailboxHandler for PlacementProbeHandler {
    fn admit(&self, mode: InboundMode, env: &Envelope) -> Result<(), Reject> {
        if env.kind == KIND_PLACEMENT_VIEW {
            return Ok(());
        }
        self.inner.admit(mode, env)
    }

    fn admit_envelope(&self, mode: InboundMode, env: &mut Envelope) -> Result<(), Reject> {
        if env.kind == KIND_PLACEMENT_VIEW {
            return Ok(());
        }
        self.inner.admit_envelope(mode, env)
    }

    fn admit_parts(&self, mode: InboundMode, parts: &EnvelopeParts) -> Result<(), Reject> {
        if parts.kind == KIND_PLACEMENT_VIEW {
            return Ok(());
        }
        self.inner.admit_parts(mode, parts)
    }

    fn admit_envelope_parts(
        &self,
        mode: InboundMode,
        parts: &mut EnvelopeParts,
    ) -> Result<(), Reject> {
        if parts.kind == KIND_PLACEMENT_VIEW {
            return Ok(());
        }
        self.inner.admit_envelope_parts(mode, parts)
    }

    fn on_tell(&self, env: Envelope) {
        if env.kind == KIND_PLACEMENT_VIEW {
            self.absorb(&env);
            return;
        }
        self.inner.on_tell(env);
    }

    fn route_tell(&self, env: Envelope) -> Result<(), Reject> {
        if env.kind == KIND_PLACEMENT_VIEW {
            self.absorb(&env);
            return Ok(());
        }
        self.inner.route_tell(env)
    }

    fn route_tell_parts(&self, parts: EnvelopeParts) -> Result<(), Reject> {
        if parts.kind == KIND_PLACEMENT_VIEW {
            self.absorb(parts.envelope());
            return Ok(());
        }
        self.inner.route_tell_parts(parts)
    }

    fn on_ask(
        &self,
        env: Envelope,
    ) -> Pin<Box<dyn Future<Output = Result<Bytes, AskHandlerError>> + Send>> {
        self.inner.on_ask(env)
    }

    fn on_ask_parts(
        &self,
        parts: EnvelopeParts,
    ) -> Pin<Box<dyn Future<Output = Result<ReplyParts, AskHandlerError>> + Send>> {
        self.inner.on_ask_parts(parts)
    }
}
