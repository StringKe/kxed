use crate::mesh::error::MeshError;
use crate::mesh::session::PeerSession;
use crate::mesh::types::MeshPeerInfo;
use parking_lot::RwLock;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::Notify;

/// 在线对等会话注册表：维护正向与反向连接、负载均衡选路与本机排水状态。
pub(crate) struct MeshRegistry {
    next_session_id: AtomicU64,
    rr_cursor: AtomicUsize,
    local_draining: AtomicBool,
    global_in_flight: Arc<AtomicUsize>,
    drain_notify: Arc<Notify>,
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
            drain_notify: Arc::new(Notify::new()),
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

    pub(crate) fn is_local_draining(&self) -> bool {
        self.local_draining.load(Ordering::Acquire)
    }

    pub(crate) fn register(&self, session: PeerSession) {
        self.sessions.write().insert(session.session_id(), session);
    }

    pub(crate) fn unregister(&self, session_id: u64) {
        self.sessions.write().remove(&session_id);
    }

    /// 选出目标服务的一个健康非排水连接；支持定向到具体 `instance_id` 或按最小在途负载均衡。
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
            .min_by_key(|s| s.in_flight())
            .expect("healthy is non-empty");
        Ok(best.clone())
    }

    /// 返回目标服务所有在线实例（按 `instance_id` 去重，优先非排水连接），用于 `broadcast_all`。
    pub(crate) fn instances_of(&self, slug: &str) -> Vec<PeerSession> {
        let guard = self.sessions.read();
        let mut by_instance: HashMap<&str, PeerSession> = HashMap::new();
        for session in guard.values().filter(|s| s.peer_slug() == slug) {
            match by_instance.get(session.instance_id()) {
                Some(existing) if !existing.is_draining() && session.is_draining() => {}
                _ => {
                    by_instance.insert(session.instance_id(), session.clone());
                }
            }
        }
        let mut list: Vec<PeerSession> = by_instance.into_values().collect();
        list.sort_by(|a, b| a.instance_id().cmp(b.instance_id()));
        list
    }

    /// 查询全部在线对端实例信息快照。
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
            })
            .collect();
        list.sort_by(|a, b| {
            a.slug
                .cmp(&b.slug)
                .then_with(|| a.instance_id.cmp(&b.instance_id))
        });
        list
    }

    /// 标记本机进入排水状态，并向所有已连接对端广播 `Drain` 控制帧。
    pub(crate) fn begin_drain(&self) {
        self.local_draining.store(true, Ordering::Release);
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
