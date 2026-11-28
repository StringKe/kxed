use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio::time::Instant;

/// 墙钟判定相对单调钟放宽的 1 秒余量，用于吸收 NTP 微调与调度抖动；后继最早在末次续约加 `lease_duration` 与不握手下界（至少 4s）后才接管。
const WALL_SLACK: Duration = Duration::from_secs(1);

/// 进程级放置租约：冻结进程虽收不到撤销信号，但租约会在 `lease_duration` 后过期并令 `locate_new` / `locate_existing` 无条件拒绝。
/// 整机挂起期间 `Instant` 停止推进，因此同时维护墙钟截止时刻，任一到期即判失效；墙钟回拨不会延长单调钟租约。
pub(super) struct PlacementLease {
    reference: Instant,
    deadline_nanos: AtomicU64,
    wall_deadline_nanos: AtomicU64,
}

impl PlacementLease {
    pub(super) fn new(now: Instant) -> Self {
        Self {
            reference: now,
            deadline_nanos: AtomicU64::new(0),
            wall_deadline_nanos: AtomicU64::new(0),
        }
    }

    pub(super) fn refresh(&self, now: Instant, ttl: Duration) {
        self.refresh_at(now, wall_nanos(), ttl);
    }

    fn refresh_at(&self, now: Instant, wall: u64, ttl: Duration) {
        let elapsed = now.saturating_duration_since(self.reference).as_nanos();
        let deadline = elapsed
            .saturating_add(ttl.as_nanos())
            .min(u128::from(u64::MAX));
        let wall_deadline = u128::from(wall)
            .saturating_add(ttl.saturating_add(WALL_SLACK).as_nanos())
            .min(u128::from(u64::MAX));
        self.wall_deadline_nanos
            .store(wall_deadline as u64, Ordering::Release);
        self.deadline_nanos
            .store(deadline as u64, Ordering::Release);
    }

    /// 两个截止时刻同时清零：下一次续约才会重新起算，期间任何判定都视为已过期。
    pub(super) fn revoke(&self) {
        self.deadline_nanos.store(0, Ordering::Release);
        self.wall_deadline_nanos.store(0, Ordering::Release);
    }

    pub(super) fn valid(&self, now: Instant) -> bool {
        self.valid_at(now, wall_nanos())
    }

    fn valid_at(&self, now: Instant, wall: u64) -> bool {
        let elapsed = now.saturating_duration_since(self.reference).as_nanos();
        elapsed < u128::from(self.deadline_nanos.load(Ordering::Acquire))
            && wall < self.wall_deadline_nanos.load(Ordering::Acquire)
    }

    /// 单调钟上的到期时刻；挂起造成的提前失效由 watch loop 下一次 tick 的回收撤销唤醒等待方。
    pub(super) fn deadline(&self) -> Instant {
        self.reference + Duration::from_nanos(self.deadline_nanos.load(Ordering::Acquire))
    }

    #[cfg(test)]
    pub(super) fn expire(&self) {
        self.deadline_nanos.store(0, Ordering::Release);
    }
}

/// 墙钟早于 unix epoch 时记为 0，挂起检测随之失效，只剩单调钟判定。
fn wall_nanos() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| {
            u64::try_from(since.as_nanos()).unwrap_or(u64::MAX)
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    const TTL: Duration = Duration::from_secs(3);
    const WALL: u64 = 1_800_000_000_000_000_000;

    fn nanos(duration: Duration) -> u64 {
        u64::try_from(duration.as_nanos()).unwrap()
    }

    /// 挂起 10s 后恢复：单调钟只走了 1s，墙钟走了 11s，租约必须已经失效。
    #[test]
    fn a_whole_machine_suspend_expires_the_lease_the_monotonic_clock_still_covers() {
        let now = Instant::now();
        let lease = PlacementLease::new(now);
        lease.refresh_at(now, WALL, TTL);
        let resumed = now + Duration::from_secs(1);
        assert!(lease.valid_at(resumed, WALL + nanos(Duration::from_secs(1))));
        assert!(!lease.valid_at(resumed, WALL + nanos(Duration::from_secs(11))));
    }

    #[test]
    fn the_wall_clock_check_allows_one_slack_second_past_the_ttl() {
        let now = Instant::now();
        let lease = PlacementLease::new(now);
        lease.refresh_at(now, WALL, TTL);
        let edge = WALL + nanos(TTL + WALL_SLACK);
        assert!(lease.valid_at(now, edge - 1));
        assert!(!lease.valid_at(now, edge));
    }

    /// 墙钟回拨不能延长租约：单调钟到期后照样失效。
    #[test]
    fn a_backward_wall_step_never_extends_the_lease() {
        let now = Instant::now();
        let lease = PlacementLease::new(now);
        lease.refresh_at(now, WALL, TTL);
        let rewound = WALL - nanos(Duration::from_secs(3_600));
        assert!(lease.valid_at(now + Duration::from_millis(2_999), rewound));
        assert!(!lease.valid_at(now + TTL, rewound));
    }
}
