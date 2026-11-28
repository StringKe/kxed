//! 本机单调钟落后于对端钟的探测。整机被 hypervisor 暂停时本机的单调钟与墙钟一起冻结，本机上没有任何依赖时钟的判定看得见这段时间；
//! 对端探针里的时钟戳取自对端自己的单调钟，相邻两帧之间对端走过的时间减去本机走过的时间，就是本机钟这段时间落后的量。

use crate::fabric::types::NodeId;
use parking_lot::Mutex;
use std::collections::HashMap;
use std::time::Duration;
use tokio::time::Instant;

/// 差值的遗忘时间常量：两侧单调钟的速率差（NTP 微调至多数百 ppm）只会累积出毫秒级偏差，暂停造成的落后在探针积压一次性送达的几毫秒内就已记满，不受遗忘影响。
const MEMORY_SECS: f64 = 5.0;

struct Track {
    generation: u64,
    stamp: u64,
    arrived: Instant,
    /// 对端钟比本机钟多走的秒数，网络排队让帧晚到时为负。
    lead_secs: f64,
}

#[derive(Default)]
pub(super) struct PeerClockLead {
    peers: Mutex<HashMap<NodeId, Track>>,
}

impl PeerClockLead {
    /// `stamp` 是对端发送这帧探针时自己单调钟的读数（纳秒），`now` 是本机收到它的时刻。
    pub(super) fn observe(&self, node: NodeId, generation: u64, stamp: u64, now: Instant) {
        let mut peers = self.peers.lock();
        let Some(track) = peers.get_mut(&node).filter(|t| t.generation == generation) else {
            peers.insert(
                node,
                Track {
                    generation,
                    stamp,
                    arrived: now,
                    lead_secs: 0.0,
                },
            );
            return;
        };
        if stamp <= track.stamp {
            return;
        }
        let peer_secs = (stamp - track.stamp) as f64 / 1e9;
        let local_secs = now.saturating_duration_since(track.arrived).as_secs_f64();
        track.lead_secs =
            track.lead_secs * (-local_secs / MEMORY_SECS).exp() + peer_secs - local_secs;
        track.stamp = stamp;
        track.arrived = now;
    }

    /// 各对端中最大的落后量达到 `at_least` 时返回它并清零全部对端，否则不动。
    /// 同一次暂停会被每个对端各自记一遍，清零之后同一段时间不会再报第二次。
    pub(super) fn take(&self, at_least: Duration) -> Option<Duration> {
        let mut peers = self.peers.lock();
        let lead = peers
            .values()
            .map(|track| track.lead_secs)
            .fold(0.0_f64, f64::max);
        if lead < at_least.as_secs_f64() || lead <= 0.0 {
            return None;
        }
        for track in peers.values_mut() {
            track.lead_secs = 0.0;
        }
        Some(Duration::from_secs_f64(lead))
    }

    pub(super) fn retain(&self, keep: impl Fn(NodeId, u64) -> bool) {
        self.peers
            .lock()
            .retain(|node, track| keep(*node, track.generation));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PEER: NodeId = NodeId(2);
    const TICK: Duration = Duration::from_millis(100);

    fn at(origin: Instant, millis: u64) -> Instant {
        origin + Duration::from_millis(millis)
    }

    fn stamp(millis: u64) -> u64 {
        millis * 1_000_000 + 1
    }

    #[test]
    fn steady_probes_leave_no_lead() {
        let lead = PeerClockLead::default();
        let origin = Instant::now();
        for step in 0..100 {
            let millis = step * TICK.as_millis() as u64;
            lead.observe(PEER, 1, stamp(millis), at(origin, millis));
        }
        assert_eq!(lead.take(Duration::from_millis(1)), None);
    }

    /// 本机钟冻结 6s：积压的探针在同一本机时刻成串到达，对端钟在这些帧之间走了 6s，本机钟没有走。
    #[test]
    fn a_stalled_local_clock_shows_up_as_the_peer_clock_running_ahead() {
        let lead = PeerClockLead::default();
        let origin = Instant::now();
        lead.observe(PEER, 1, stamp(0), at(origin, 0));
        lead.observe(PEER, 1, stamp(100), at(origin, 100));
        for step in 2..=61 {
            lead.observe(PEER, 1, stamp(step * 100), at(origin, 100));
        }
        let taken = lead.take(Duration::from_millis(250)).expect("a stall");
        assert!(taken > Duration::from_millis(5_800), "{taken:?}");
        assert_eq!(lead.take(Duration::from_millis(1)), None);
    }

    /// 网络分区恢复：本机钟照常走了 2s，积压的帧随后成串到达，前一段的负值与后一段的正值抵消。
    #[test]
    fn a_partition_that_heals_with_queued_probes_is_not_a_stall() {
        let lead = PeerClockLead::default();
        let origin = Instant::now();
        lead.observe(PEER, 1, stamp(0), at(origin, 0));
        for step in 1..=20 {
            lead.observe(PEER, 1, stamp(step * 100), at(origin, 2_000));
        }
        assert_eq!(lead.take(Duration::from_millis(50)), None);
    }

    #[test]
    fn a_restarted_peer_starts_a_new_baseline() {
        let lead = PeerClockLead::default();
        let origin = Instant::now();
        lead.observe(PEER, 1, stamp(50_000), at(origin, 0));
        lead.observe(PEER, 2, stamp(10), at(origin, 100));
        lead.observe(PEER, 2, stamp(110), at(origin, 200));
        assert_eq!(lead.take(Duration::from_millis(1)), None);
    }

    /// 两侧单调钟相差 500ppm 且持续一小时，遗忘让偏差停在毫秒级。
    #[test]
    fn a_steady_rate_difference_never_reaches_the_stall_threshold() {
        let lead = PeerClockLead::default();
        let origin = Instant::now();
        let mut worst = 0.0_f64;
        for step in 0..36_000_u64 {
            let local = step * 100;
            let peer = local + local / 2_000;
            lead.observe(PEER, 1, stamp(peer), at(origin, local));
            let current = lead.peers.lock().get(&PEER).map_or(0.0, |t| t.lead_secs);
            worst = worst.max(current);
        }
        assert!(worst < 0.02, "{worst}");
    }
}
