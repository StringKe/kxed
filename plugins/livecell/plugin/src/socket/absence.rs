use std::time::Duration;
use tokio::time::Instant;

/// relay 侧的 owner 离开判定：缺席满离开保持期才算离开，与 owner 侧回收 attachment 的判据对称，
/// 一次 gossip 抖动不触发重挂。
pub(super) struct OwnerAbsence {
    hold: Duration,
    deadline: Option<Instant>,
}

impl OwnerAbsence {
    pub(super) fn new(hold: Duration) -> Self {
        Self {
            hold,
            deadline: None,
        }
    }

    /// 成员视图变化后调用：owner 回到视图即清零，持续缺席保留最初的截止时刻。
    pub(super) fn observe(&mut self, live: bool, now: Instant) {
        self.deadline = match (live, self.deadline) {
            (true, _) => None,
            (false, None) => Some(now + self.hold),
            (false, deadline) => deadline,
        };
    }

    pub(super) async fn elapsed(&self) {
        match self.deadline {
            Some(deadline) => tokio::time::sleep_until(deadline).await,
            None => std::future::pending().await,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::OwnerAbsence;
    use futures_util::FutureExt;
    use std::time::Duration;
    use tokio::time::Instant;

    const HOLD: Duration = Duration::from_secs(5);

    #[tokio::test(start_paused = true)]
    async fn a_flap_shorter_than_the_hold_never_declares_the_owner_gone() {
        let mut absence = OwnerAbsence::new(HOLD);
        absence.observe(false, Instant::now());
        tokio::time::advance(HOLD / 2).await;
        absence.observe(true, Instant::now());
        tokio::time::advance(HOLD * 2).await;
        assert!(absence.elapsed().now_or_never().is_none());
    }

    #[tokio::test(start_paused = true)]
    async fn a_continued_absence_keeps_its_first_deadline() {
        let mut absence = OwnerAbsence::new(HOLD);
        let started = Instant::now();
        absence.observe(false, started);
        tokio::time::advance(HOLD / 2).await;
        absence.observe(false, Instant::now());
        assert!(absence.elapsed().now_or_never().is_none());
        absence.elapsed().await;
        assert_eq!(Instant::now().duration_since(started), HOLD);
    }
}
