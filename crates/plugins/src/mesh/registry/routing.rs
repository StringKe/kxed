use super::{HealthyInstances, MeshRegistry};
use crate::mesh::error::MeshError;
use crate::mesh::session::PeerSession;
use crate::mesh::types::{MeshInstanceInfo, MeshPeerInfo};
use std::collections::HashMap;
use std::sync::atomic::Ordering;
use std::time::Duration;

impl MeshRegistry {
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
