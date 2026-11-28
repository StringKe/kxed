//! 放置视图指纹的定向推送与新鲜度记账：gossip kv 副本没有时效上界，落后进程能用过期副本凑满一个 quorum，领先进程同时用新副本凑满另一个，两个「多数派」失去交集，各自在不同候选集上算 HRW，产生双 owner。

use super::clock_lead::PeerClockLead;
use super::echo::{ProbeClock, ProbeFrame};
use super::silence::SilenceLedger;
use crate::fabric::handle::{FabricHandle, MembershipProjection};
use crate::fabric::session::CloseReason;
use crate::fabric::types::{Dest, Envelope, EnvelopeParts, NodeId, KIND_PLACEMENT_VIEW};
use parking_lot::Mutex;
use std::collections::HashMap;
use std::sync::atomic::Ordering;
use std::time::Duration;
use tokio::time::Instant;

/// 推送间隔是 mesh tick（100ms），TTL 留 30 次机会：正常抖动、一次 Busy 或一轮 GC 都不会把稳定集群打成 degraded，连续 3 秒收不到才算这条 TCP 面失联。
pub const PLACEMENT_PROBE_TTL: Duration = Duration::from_secs(3);
/// 连续这么久收不到对端探针就判定这条 TCP 面已死。取值远大于 TTL：TTL 只让放置面暂时 degraded，拆连接必须留足够余量给一次 GC、一段 Busy 和一次 gossip 抖动。
pub(in crate::fabric::handle) const PLACEMENT_PROBE_SILENCE: Duration = Duration::from_secs(15);

/// `fresh_at` 是对端采样 `digest` 时刻的下界（见 [`super::echo`]），`None` 表示还没收到回显；
/// `arrived` 只服务于 TCP 面是否还活着的判断，不参与 agreement。
struct Probe {
    digest: u64,
    fresh_at: Option<Instant>,
    arrived: Instant,
}

#[derive(Default)]
pub(in crate::fabric::handle) struct PlacementProbes {
    entries: Mutex<HashMap<NodeId, Probe>>,
    /// 每个对端当前 session 的安装时刻。沉默从探针到达与安装两者较晚者起算：从没收到过探针的新 session 也要按时限回收，上一条 session 的过时探针也不能缩短新 session 的时限。
    installed: Mutex<HashMap<NodeId, Instant>>,
    clock: ProbeClock,
    lead: PeerClockLead,
    pub(super) silence: SilenceLedger,
}

impl PlacementProbes {
    pub(super) fn record(&self, node: NodeId, generation: u64, frame: &ProbeFrame) {
        let now = Instant::now();
        self.clock.heard(node, generation, frame.stamp);
        self.lead.observe(node, generation, frame.stamp, now);
        let probe = Probe {
            digest: frame.digest,
            fresh_at: self.clock.resolve(frame.echo, now),
            arrived: now,
        };
        self.entries.lock().insert(node, probe);
        self.silence.probe(node);
    }

    pub(in crate::fabric::handle) fn agrees(&self, node: NodeId, view: u64) -> bool {
        self.entries.lock().get(&node).is_some_and(|probe| {
            probe.digest == view
                && probe
                    .fresh_at
                    .is_some_and(|at| at.elapsed() <= PLACEMENT_PROBE_TTL)
        })
    }

    /// 不看指纹是否一致，只看 TTL 内有没有探针到达。
    fn silent_among(&self, members: &MembershipProjection) -> usize {
        let entries = self.entries.lock();
        members
            .keys()
            .filter(|node| {
                !entries
                    .get(*node)
                    .is_some_and(|probe| probe.arrived.elapsed() <= PLACEMENT_PROBE_TTL)
            })
            .count()
    }

    /// 只保留仍在 membership 投影里的对端，已离开的条目不会累积。
    pub(in crate::fabric::handle) fn retain_members(&self, members: &MembershipProjection) {
        self.entries
            .lock()
            .retain(|node, _| members.contains_key(node));
        self.installed
            .lock()
            .retain(|node, _| members.contains_key(node));
        self.clock.retain_members(members);
        self.lead.retain(|node, generation| {
            members
                .get(&node)
                .is_some_and(|peer| peer.generation == generation)
        });
    }

    pub(in crate::fabric::handle) fn take_clock_lead(
        &self,
        at_least: Duration,
    ) -> Option<Duration> {
        self.lead.take(at_least)
    }

    pub(in crate::fabric::handle) fn session_installed(&self, node: NodeId) {
        self.installed.lock().insert(node, Instant::now());
    }

    /// 摘掉并返回沉默过久的对端。必须摘掉而不是只读：留着会让重建的 session 在下一个 tick 因为同一条过期记录再次被判死，退化成永不收敛的重连风暴。
    fn take_silent(&self) -> Vec<NodeId> {
        let mut entries = self.entries.lock();
        let mut installed = self.installed.lock();
        let mut silent: Vec<NodeId> = entries.keys().chain(installed.keys()).copied().collect();
        silent.sort_unstable();
        silent.dedup();
        silent.retain(|node| {
            let arrived = entries.get(node).map(|probe| probe.arrived);
            arrived
                .max(installed.get(node).copied())
                .is_some_and(|at| at.elapsed() > PLACEMENT_PROBE_SILENCE)
        });
        for node in &silent {
            entries.remove(node);
            installed.remove(node);
        }
        silent
    }
}

impl FabricHandle {
    /// mesh loop 每 tick 调用：把本机指纹推给每条 session。失败不清除对端既有条目，让它按 TTL 自然过期，一次 Busy 不至于立刻把放置面打成 degraded。
    pub(in crate::fabric::handle) fn publish_placement_view(&self, members: &MembershipProjection) {
        let probes = &self.inner.placement_probes;
        probes.retain_members(members);
        if members.is_empty() {
            return;
        }
        let stamp = probes.clock.stamp(Instant::now());
        // 回显必须先于采样指纹读取，否则采样之后才到的时钟戳会把新鲜度记得比指纹更晚。
        let echoes: Vec<(NodeId, u64)> = members
            .values()
            .map(|peer| (peer.id, probes.clock.echo_for(peer.id, peer.generation)))
            .collect();
        let digest = self.local_projection_digest();
        for (peer, echo) in echoes {
            let frame = ProbeFrame {
                digest,
                stamp,
                echo,
            };
            let envelope = Envelope {
                id: self.next_id(),
                corr: 0,
                kind: KIND_PLACEMENT_VIEW,
                dest: Dest::Node(peer),
                payload: frame.encode(),
                want_ack: false,
                source: Some(self.inner.local_id),
                source_generation: Some(self.inner.generation),
                route_applied: true,
                trace: None,
            };
            if let Ok(parts) = EnvelopeParts::plain(envelope) {
                let _ = self.remote_enqueue_parts(peer, parts);
            }
        }
    }

    /// 静默黑洞的 TCP 面不产生任何事件：UDP gossip 仍把对端算作 live，HRW 继续把约 1/N 的实体判给一个再也送不到的进程。探针每 tick 一帧，长时间收不到就主动拆掉这条 session，交给 mesh 下一个 tick 重新 dial。
    pub(in crate::fabric::handle) fn reap_silent_sessions(&self) {
        for node in self.inner.placement_probes.take_silent() {
            let session = self.inner.sessions.lock().get(&node).cloned();
            let Some(session) = session.filter(|session| !session.is_closed()) else {
                continue;
            };
            self.inner
                .metrics
                .silent_session_reaps
                .fetch_add(1, Ordering::Relaxed);
            tracing::warn!(
                peer = %node,
                "no placement probe from the peer; closing the silent Fabric session"
            );
            session.close(CloseReason::Silent);
        }
    }

    /// TCP 面收不到探针的成员要沉默满 `PLACEMENT_PROBE_SILENCE` 并被 quorum 报告才退出候选集，在此之前仍会被 HRW 选为 owner，本机放置面却不因它 degraded，这个数是这段时间唯一的信号。
    pub(in crate::fabric::handle) fn record_silent_peers(&self, members: &MembershipProjection) {
        let silent = self.inner.placement_probes.silent_among(members);
        self.inner
            .metrics
            .placement_silent_peers
            .store(silent as u64, Ordering::Relaxed);
    }

    #[cfg(test)]
    pub(crate) fn record_test_placement_view(&self, node: NodeId, digest: u64) {
        let now = Instant::now();
        let probe = Probe {
            digest,
            fresh_at: Some(now),
            arrived: now,
        };
        let probes = &self.inner.placement_probes;
        probes.entries.lock().insert(node, probe);
        probes.silence.probe(node);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(probes: &PlacementProbes, digest: u64, echoed: Option<Instant>) -> ProbeFrame {
        let echo = echoed.map_or(0, |at| probes.clock.stamp(at));
        ProbeFrame {
            digest,
            stamp: 7,
            echo,
        }
    }

    /// 探针在队列、重传或接收端积压里耽搁多久，过时指纹都不能因为刚到达而显得新鲜。
    #[tokio::test(start_paused = true)]
    async fn a_late_probe_is_only_as_fresh_as_the_stamp_it_echoes() {
        let probes = PlacementProbes::default();
        let peer = NodeId(2);
        let sent = Instant::now();
        tokio::time::advance(PLACEMENT_PROBE_TTL + Duration::from_millis(1)).await;
        probes.record(peer, 1, &frame(&probes, 9, Some(sent)));
        assert!(!probes.agrees(peer, 9));
        probes.record(peer, 1, &frame(&probes, 9, None));
        assert!(!probes.agrees(peer, 9));
        probes.record(peer, 1, &frame(&probes, 9, Some(Instant::now())));
        assert!(probes.agrees(peer, 9));
        assert!(!probes.agrees(peer, 8));
    }

    #[tokio::test(start_paused = true)]
    async fn only_stamps_this_process_issued_to_the_same_generation_are_echoed() {
        let clock = ProbeClock::default();
        let now = Instant::now();
        assert_eq!(clock.resolve(clock.stamp(now), now), Some(now));
        assert_eq!(clock.resolve(0, now), None);
        let later = clock.stamp(now + Duration::from_secs(1));
        assert_eq!(clock.resolve(later, now), None);
        clock.heard(NodeId(2), 1, 42);
        assert_eq!(clock.echo_for(NodeId(2), 1), 42);
        assert_eq!(clock.echo_for(NodeId(2), 2), 0);
        assert_eq!(clock.echo_for(NodeId(3), 1), 0);
    }

    #[test]
    fn probe_frames_round_trip_and_reject_other_lengths() {
        let frame = ProbeFrame {
            digest: u64::MAX,
            stamp: 1,
            echo: 2,
        };
        let decoded = ProbeFrame::decode(&frame.encode()).expect("24-byte frame");
        assert_eq!(
            (decoded.digest, decoded.stamp, decoded.echo),
            (u64::MAX, 1, 2)
        );
        assert!(ProbeFrame::decode(&u64::MAX.to_le_bytes()).is_none());
    }
}
