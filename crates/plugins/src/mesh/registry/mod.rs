mod mutual;
mod routing;

use crate::mesh::replay::ReplayWindow;
use crate::mesh::session::PeerSession;
use crate::mesh::types::MeshDirection;
use parking_lot::RwLock;
use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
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
    mutual: mutual::MutualDialing,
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
            mutual: mutual::MutualDialing::new(),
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

    pub(crate) fn has_healthy_inbound(&self, slug: &str, instance_id: &str) -> bool {
        self.sessions.read().values().any(|s| {
            s.peer_slug() == slug
                && s.instance_id() == instance_id
                && s.direction() == MeshDirection::Inbound
                && !s.is_draining()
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

    /// 原子执行握手后的会话注册与冲突仲裁：异 `boot_id` 返回 `NeedProbe` 锁外探活，
    /// 同 `boot_id` 双向互拨按字典序 Tie-Break，同 `dial_slot` 高 `conn_epoch` 淘汰旧非排水会话。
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
}
