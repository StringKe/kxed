use crate::mesh::error::MeshError;
use crate::mesh::replay::ReplayWindow;
use crate::mesh::session::PeerSession;
use crate::mesh::types::{MeshDirection, MeshInstanceInfo, MeshPeerInfo};
use parking_lot::RwLock;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::Notify;

/// 入站连接并发配额守卫，释放时自动归还计数。
pub(crate) struct InboundConnectionGuard {
    counter: Arc<AtomicUsize>,
}

impl Drop for InboundConnectionGuard {
    fn drop(&mut self) {
        self.counter.fetch_sub(1, Ordering::AcqRel);
    }
}

/// 目标服务健康非排水实例选路结果，供 `broadcast` / `broadcast_all` 使用。
pub(crate) struct HealthyInstances {
    pub(crate) sessions: Vec<PeerSession>,
    pub(crate) skipped_draining: usize,
}

/// 握手后注册仲裁结果。
pub(crate) enum RegisterAttempt {
    /// 成功注册，返回需在锁外主动关闭的被淘汰旧会话列表。
    Registered { evicted: Vec<PeerSession> },
    /// 同 `(peer_slug, instance_id, boot_id)` 同拨号槽位收到不高于现存代次的旧连接。
    StaleEpoch { existing_epoch: u64 },
    /// 同 `(peer_slug, instance_id, boot_id)` 双向互拨，当前方向按确定性规则让步。
    DuplicateDirection,
    /// 存在同 `(peer_slug, instance_id)` 非排水但 `boot_id` 不同的旧会话，需锁外即时探活仲裁。
    NeedProbe {
        conflicting_boot_id: [u8; 16],
        representative: PeerSession,
    },
}

/// 在线对等会话注册表：维护正向与反向连接、防重放窗口、入站连接上限、RTT 感知负载均衡与本机排水状态。
pub(crate) struct MeshRegistry {
    next_session_id: AtomicU64,
    rr_cursor: AtomicUsize,
    local_draining: AtomicBool,
    global_in_flight: Arc<AtomicUsize>,
    inbound_connections: Arc<AtomicUsize>,
    drain_notify: Arc<Notify>,
    inbound_unregistered: Arc<Notify>,
    replay: ReplayWindow,
    sessions: RwLock<HashMap<u64, PeerSession>>,
}

impl Default for MeshRegistry {
    fn default() -> Self {
        Self::new()
    }
}

impl MeshRegistry {
    pub(crate) fn new() -> Self {
        Self {
            next_session_id: AtomicU64::new(1),
            rr_cursor: AtomicUsize::new(0),
            local_draining: AtomicBool::new(false),
            global_in_flight: Arc::new(AtomicUsize::new(0)),
            inbound_connections: Arc::new(AtomicUsize::new(0)),
            drain_notify: Arc::new(Notify::new()),
            inbound_unregistered: Arc::new(Notify::new()),
            replay: ReplayWindow::new(),
            sessions: RwLock::new(HashMap::new()),
        }
    }

    pub(crate) fn next_session_id(&self) -> u64 {
        self.next_session_id.fetch_add(1, Ordering::Relaxed)
    }

    pub(crate) fn global_in_flight(&self) -> Arc<AtomicUsize> {
        Arc::clone(&self.global_in_flight)
    }

    pub(crate) fn drain_notify(&self) -> Arc<Notify> {
        Arc::clone(&self.drain_notify)
    }

    pub(crate) fn inbound_unregistered_notify(&self) -> Arc<Notify> {
        Arc::clone(&self.inbound_unregistered)
    }

    pub(crate) fn has_healthy_inbound(&self, slug: &str) -> bool {
        self.sessions.read().values().any(|s| {
            s.peer_slug() == slug && s.direction() == MeshDirection::Inbound && !s.is_draining()
        })
    }

    pub(crate) fn is_local_draining(&self) -> bool {
        self.local_draining.load(Ordering::Acquire)
    }

    #[cfg(test)]
    pub(crate) fn inbound_connections(&self) -> usize {
        self.inbound_connections.load(Ordering::Acquire)
    }

    /// 原子占用一条入站连接配额；超过 `max_connections` 返回 `None`。
    pub(crate) fn try_acquire_inbound(
        &self,
        max_connections: usize,
    ) -> Option<InboundConnectionGuard> {
        let mut current = self.inbound_connections.load(Ordering::Acquire);
        loop {
            if current >= max_connections {
                return None;
            }
            match self.inbound_connections.compare_exchange_weak(
                current,
                current + 1,
                Ordering::AcqRel,
                Ordering::Acquire,
            ) {
                Ok(_) => {
                    return Some(InboundConnectionGuard {
                        counter: Arc::clone(&self.inbound_connections),
                    });
                }
                Err(observed) => current = observed,
            }
        }
    }

    /// 校验 `(app_slug, nonce)` 是否未在防重放窗口内出现。
    pub(crate) fn accepts_nonce(&self, app_slug: &str, nonce: [u8; 16]) -> bool {
        self.replay.accepts(app_slug, nonce)
    }

    #[cfg(test)]
    pub(crate) fn register(&self, session: PeerSession) {
        self.sessions.write().insert(session.session_id(), session);
    }

    /// 原子执行握手后的会话注册与冲突仲裁：
    /// 1. 非排水异 `boot_id` -> 返回 `NeedProbe` 交由锁外探活仲裁；
    /// 2. 同 `boot_id` 反方向非排水（双向互拨） -> 按字典序确定性 Tie-Break；
    /// 3. 同 `boot_id` 同 `dial_slot` 非排水 -> 高 `conn_epoch` 淘汰旧非排水会话，否则返 `StaleEpoch`。
    pub(crate) fn try_register(
        &self,
        session: PeerSession,
        local_slug: &str,
        local_instance_id: &str,
        local_boot_id: [u8; 16],
    ) -> RegisterAttempt {
        let mut guard = self.sessions.write();

        let peer_slug = session.peer_slug();
        let instance_id = session.instance_id();
        let boot_id = session.boot_id();

        if let Some(rep) = guard
            .values()
            .filter(|s| {
                s.peer_slug() == peer_slug
                    && s.instance_id() == instance_id
                    && !s.is_draining()
                    && s.boot_id() != boot_id
            })
            .min_by_key(|s| (s.in_flight(), s.ewma_rtt_us(), s.session_id()))
        {
            return RegisterAttempt::NeedProbe {
                conflicting_boot_id: rep.boot_id(),
                representative: rep.clone(),
            };
        }

        let reverse_ids: Vec<u64> = guard
            .values()
            .filter(|s| {
                s.peer_slug() == peer_slug
                    && s.instance_id() == instance_id
                    && s.boot_id() == boot_id
                    && s.direction() != session.direction()
                    && !s.is_draining()
            })
            .map(PeerSession::session_id)
            .collect();

        let mut evicted = Vec::new();
        let mut evicted_inbound = false;

        if !reverse_ids.is_empty() {
            let local_key = (local_slug, local_instance_id, local_boot_id);
            let peer_key = (peer_slug, instance_id, boot_id);
            let winning_direction = if local_key < peer_key {
                MeshDirection::Outbound
            } else {
                MeshDirection::Inbound
            };
            if session.direction() != winning_direction {
                return RegisterAttempt::DuplicateDirection;
            }
            for id in reverse_ids {
                if let Some(old) = guard.remove(&id) {
                    if old.direction() == MeshDirection::Inbound {
                        evicted_inbound = true;
                    }
                    evicted.push(old);
                    metrics::counter!(
                        "kxed_mesh_sessions_evict_total",
                        "reason" => "duplicate_direction"
                    )
                    .increment(1);
                }
            }
        }

        if let Some(slot) = session.dial_slot() {
            let same_slot: Vec<(u64, u64)> = guard
                .values()
                .filter(|s| {
                    s.peer_slug() == peer_slug
                        && s.instance_id() == instance_id
                        && s.boot_id() == boot_id
                        && s.direction() == session.direction()
                        && s.dial_slot() == Some(slot)
                        && !s.is_draining()
                })
                .map(|s| (s.session_id(), s.conn_epoch()))
                .collect();

            if let Some((_, existing_epoch)) = same_slot
                .iter()
                .copied()
                .find(|&(_, existing_epoch)| session.conn_epoch() <= existing_epoch)
            {
                return RegisterAttempt::StaleEpoch { existing_epoch };
            }

            for (id, _) in same_slot {
                if let Some(old) = guard.remove(&id) {
                    if old.direction() == MeshDirection::Inbound {
                        evicted_inbound = true;
                    }
                    evicted.push(old);
                    metrics::counter!(
                        "kxed_mesh_sessions_evict_total",
                        "reason" => "slot_reconnect"
                    )
                    .increment(1);
                }
            }
        }

        guard.insert(session.session_id(), session);
        drop(guard);

        if evicted_inbound {
            self.inbound_unregistered.notify_waiters();
        }
        RegisterAttempt::Registered { evicted }
    }

    /// 淘汰已确认失活的旧 `boot_id` 全部会话，返回待锁外关闭的会话列表。
    pub(crate) fn evict_boot(
        &self,
        slug: &str,
        instance_id: &str,
        boot_id: [u8; 16],
    ) -> Vec<PeerSession> {
        let mut guard = self.sessions.write();
        let dead_ids: Vec<u64> = guard
            .values()
            .filter(|s| {
                s.peer_slug() == slug && s.instance_id() == instance_id && s.boot_id() == boot_id
            })
            .map(PeerSession::session_id)
            .collect();
        let mut evicted = Vec::with_capacity(dead_ids.len());
        let mut evicted_inbound = false;
        for id in dead_ids {
            if let Some(old) = guard.remove(&id) {
                if old.direction() == MeshDirection::Inbound {
                    evicted_inbound = true;
                }
                evicted.push(old);
                metrics::counter!(
                    "kxed_mesh_sessions_evict_total",
                    "reason" => "ghost_incarnation"
                )
                .increment(1);
            }
        }
        drop(guard);
        if evicted_inbound {
            self.inbound_unregistered.notify_waiters();
        }
        evicted
    }

    pub(crate) fn unregister(&self, session_id: u64) {
        let removed = self.sessions.write().remove(&session_id);
        if removed.is_some_and(|s| s.direction() == MeshDirection::Inbound) {
            self.inbound_unregistered.notify_waiters();
        }
    }

    /// 选出目标服务的一个健康非排水连接；支持定向到具体 `instance_id` 或综合在途数与 EWMA RTT 负载均衡。
    pub(crate) fn select(
        &self,
        slug: &str,
        instance_id: Option<&str>,
    ) -> Result<PeerSession, MeshError> {
        let guard = self.sessions.read();
        let mut matched: Vec<&PeerSession> = guard
            .values()
            .filter(|s| s.peer_slug() == slug)
            .filter(|s| instance_id.is_none_or(|id| s.instance_id() == id))
            .collect();
        if matched.is_empty() {
            return Err(MeshError::PeerOffline {
                peer: slug.to_owned(),
            });
        }
        matched.sort_by_key(|s| s.session_id());

        let healthy: Vec<&PeerSession> = matched
            .iter()
            .copied()
            .filter(|s| !s.is_draining())
            .collect();
        if healthy.is_empty() {
            return Err(MeshError::PeerDraining {
                peer: slug.to_owned(),
            });
        }

        let start = self.rr_cursor.fetch_add(1, Ordering::Relaxed) % healthy.len();
        let best = (0..healthy.len())
            .map(|offset| healthy[(start + offset) % healthy.len()])
            .min_by_key(|s| (s.in_flight(), s.ewma_rtt_us()))
            .expect("healthy is non-empty");
        Ok(best.clone())
    }

    /// 返回目标服务全部健康非排水实例（按 `instance_id` 去重，每实例选 `(in_flight, ewma_rtt_us, session_id)` 最优 1 条），并统计跳过的排水实例数。
    pub(crate) fn healthy_instances_of(&self, slug: &str) -> Result<HealthyInstances, MeshError> {
        let guard = self.sessions.read();
        let mut any_matched = false;
        let mut by_instance: HashMap<&str, Option<PeerSession>> = HashMap::new();
        for session in guard.values().filter(|s| s.peer_slug() == slug) {
            any_matched = true;
            let entry = by_instance.entry(session.instance_id()).or_insert(None);
            if session.is_draining() {
                continue;
            }
            let should_replace = match entry {
                None => true,
                Some(existing) => {
                    (
                        session.in_flight(),
                        session.ewma_rtt_us(),
                        session.session_id(),
                    ) < (
                        existing.in_flight(),
                        existing.ewma_rtt_us(),
                        existing.session_id(),
                    )
                }
            };
            if should_replace {
                *entry = Some(session.clone());
            }
        }
        if !any_matched {
            return Err(MeshError::PeerOffline {
                peer: slug.to_owned(),
            });
        }
        let mut sessions = Vec::new();
        let mut skipped_draining = 0usize;
        for picked in by_instance.into_values() {
            match picked {
                Some(session) => sessions.push(session),
                None => skipped_draining += 1,
            }
        }
        if sessions.is_empty() {
            return Err(MeshError::PeerDraining {
                peer: slug.to_owned(),
            });
        }
        sessions.sort_by(|a, b| a.instance_id().cmp(b.instance_id()));
        Ok(HealthyInstances {
            sessions,
            skipped_draining,
        })
    }

    /// 查询全部在线对端连接快照。
    pub(crate) fn peers(&self) -> Vec<MeshPeerInfo> {
        let guard = self.sessions.read();
        let mut list: Vec<MeshPeerInfo> = guard
            .values()
            .map(|s| MeshPeerInfo {
                slug: s.peer_slug().to_owned(),
                instance_id: s.instance_id().to_owned(),
                direction: s.direction(),
                draining: s.is_draining(),
                in_flight: s.in_flight(),
                rtt_ms: s.rtt_ms(),
            })
            .collect();
        list.sort_by(|a, b| {
            a.slug
                .cmp(&b.slug)
                .then_with(|| a.instance_id.cmp(&b.instance_id))
        });
        list
    }

    /// 查询按 `(slug, instance_id)` 聚合的在线对端实例视图。
    pub(crate) fn instances(&self) -> Vec<MeshInstanceInfo> {
        let guard = self.sessions.read();
        let mut by_key: HashMap<(&str, &str), MeshInstanceInfo> = HashMap::new();
        for session in guard.values() {
            let key = (session.peer_slug(), session.instance_id());
            let entry = by_key.entry(key).or_insert_with(|| MeshInstanceInfo {
                slug: session.peer_slug().to_owned(),
                instance_id: session.instance_id().to_owned(),
                connections: 0,
                healthy_connections: 0,
                draining: true,
                in_flight: 0,
                min_rtt_ms: None,
            });
            entry.connections += 1;
            if !session.is_draining() {
                entry.healthy_connections += 1;
                entry.draining = false;
            }
            entry.in_flight += session.in_flight();
            if let Some(rtt) = session.rtt_ms() {
                entry.min_rtt_ms = Some(entry.min_rtt_ms.map_or(rtt, |prev| prev.min(rtt)));
            }
        }
        let mut list: Vec<MeshInstanceInfo> = by_key.into_values().collect();
        list.sort_by(|a, b| {
            a.slug
                .cmp(&b.slug)
                .then_with(|| a.instance_id.cmp(&b.instance_id))
        });
        list
    }

    /// 标记本机进入排水状态，并向所有已连接对端广播 `Drain` 控制帧（幂等，重跑安全）。
    pub(crate) fn begin_drain(&self) {
        if self.local_draining.swap(true, Ordering::AcqRel) {
            return;
        }
        let sessions: Vec<PeerSession> = self.sessions.read().values().cloned().collect();
        for session in sessions {
            session.send_drain();
        }
        metrics::counter!("kxed_mesh_drains_total", "direction" => "outbound").increment(1);
    }

    /// 等待本机入站在途请求清零，最多等待 `budget`。
    pub(crate) async fn wait_in_flight_zero(&self, budget: Duration) {
        let _ = tokio::time::timeout(budget, async {
            while self.global_in_flight.load(Ordering::Acquire) > 0 {
                let notified = self.drain_notify.notified();
                if self.global_in_flight.load(Ordering::Acquire) == 0 {
                    break;
                }
                notified.await;
            }
        })
        .await;
    }

    /// 主动关闭全部活跃会话。
    pub(crate) fn close_all(&self) {
        let sessions: Vec<PeerSession> = self.sessions.read().values().cloned().collect();
        for session in sessions {
            session.close();
        }
    }
}
