use std::time::Duration;
use tokio::time::Instant;

/// relay 侧的 owner 离开判定：缺席满离开保持期才算离开，与 owner 侧回收 attachment 的判据对称，
/// 一次 gossip 抖动不触发重挂。keepalive 连续投递失败满 connection_idle_timeout 同样算离开：
/// owner 此时已按 ttl 摘除 attachment，成员视图却可能仍显示它存活。
pub(super) struct OwnerAbsence {
    hold: Duration,
    deadline: Option<Instant>,
    undelivered_hold: Duration,
    undelivered: Option<Instant>,
}

impl OwnerAbsence {
    pub(super) fn new(hold: Duration, undelivered_hold: Duration) -> Self {
        Self {
            hold,
            deadline: None,
            undelivered_hold,
            undelivered: None,
        }
    }

    /// 成员视图变化后调用：owner 回到视图即清零，持续缺席保留最初的截止时刻。
    pub(super) fn observe(&mut self, live: bool, now: Instant) {
        self.deadline = next_deadline(live, self.deadline, now + self.hold);
    }

    /// 每次 keepalive 投递后调用：成功即清零，连续失败保留首次失败起算的截止时刻。
    pub(super) fn observe_delivery(&mut self, delivered: bool, now: Instant) {
        self.undelivered = next_deadline(delivered, self.undelivered, now + self.undelivered_hold);
    }

    pub(super) async fn elapsed(&self) {
        let deadline = match (self.deadline, self.undelivered) {
            (Some(left), Some(unreachable)) => Some(left.min(unreachable)),
            (left, unreachable) => left.or(unreachable),
        };
        match deadline {
            Some(deadline) => tokio::time::sleep_until(deadline).await,
            None => std::future::pending().await,
        }
    }
}

fn next_deadline(healthy: bool, current: Option<Instant>, fresh: Instant) -> Option<Instant> {
    match (healthy, current) {
        (true, _) => None,
        (false, None) => Some(fresh),
        (false, current) => current,
    }
}

#[cfg(test)]
mod tests {
    use super::OwnerAbsence;
    use futures_util::FutureExt;
    use std::time::Duration;
    use tokio::time::Instant;

    const HOLD: Duration = Duration::from_secs(5);
    const TTL: Duration = Duration::from_secs(15);

    #[tokio::test(start_paused = true)]
    async fn a_flap_shorter_than_the_hold_never_declares_the_owner_gone() {
        let mut absence = OwnerAbsence::new(HOLD, TTL);
        absence.observe(false, Instant::now());
        tokio::time::advance(HOLD / 2).await;
        absence.observe(true, Instant::now());
        tokio::time::advance(HOLD * 2).await;
        assert!(absence.elapsed().now_or_never().is_none());
    }

    #[tokio::test(start_paused = true)]
    async fn a_continued_absence_keeps_its_first_deadline() {
        let mut absence = OwnerAbsence::new(HOLD, TTL);
        let started = Instant::now();
        absence.observe(false, started);
        tokio::time::advance(HOLD / 2).await;
        absence.observe(false, Instant::now());
        assert!(absence.elapsed().now_or_never().is_none());
        absence.elapsed().await;
        assert_eq!(Instant::now().duration_since(started), HOLD);
    }

    #[tokio::test(start_paused = true)]
    async fn keepalives_failing_for_the_whole_ttl_declare_a_live_owner_gone() {
        let mut absence = OwnerAbsence::new(HOLD, TTL);
        let started = Instant::now();
        absence.observe(true, started);
        for _ in 0..3 {
            absence.observe_delivery(false, Instant::now());
            assert!(absence.elapsed().now_or_never().is_none());
            tokio::time::advance(TTL / 3 - Duration::from_millis(1)).await;
        }
        absence.elapsed().await;
        assert_eq!(Instant::now().duration_since(started), TTL);
    }

    #[tokio::test(start_paused = true)]
    async fn one_delivered_keepalive_resets_the_failure_window() {
        let mut absence = OwnerAbsence::new(HOLD, TTL);
        absence.observe_delivery(false, Instant::now());
        tokio::time::advance(TTL - Duration::from_secs(1)).await;
        absence.observe_delivery(true, Instant::now());
        tokio::time::advance(TTL * 2).await;
        assert!(absence.elapsed().now_or_never().is_none());
    }
}
