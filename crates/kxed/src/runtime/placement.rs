use crate::FabricHandle;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant};

/// 放置面 degraded 是集群事件：滚动更新、gossip 收敛和短暂分区都会制造秒级抖动。readiness 只在连续 degraded
/// 超过这个窗口后才翻转，否则探针会在正常收敛期间反复摘挂流量。
pub(crate) const PLACEMENT_DEGRADED_GRACE: Duration = Duration::from_secs(30);

pub(crate) struct PlacementReadiness {
    origin: Instant,
    grace_millis: AtomicU64,
    degraded_since: AtomicU64,
    converged: AtomicBool,
}

impl PlacementReadiness {
    pub(crate) fn new() -> Self {
        Self {
            origin: Instant::now(),
            grace_millis: AtomicU64::new(millis(PLACEMENT_DEGRADED_GRACE)),
            degraded_since: AtomicU64::new(0),
            converged: AtomicBool::new(false),
        }
    }

    /// 只有声明承载放置的进程才把放置面纳入 readiness：不承载 Resident 的进程候选集恒为空，
    /// degraded 对它没有含义，接进 readiness 会让每个普通 backend 进程永远 not ready。
    pub(crate) fn is_ready(&self, fabric: &FabricHandle) -> bool {
        let degraded = fabric.resident_hosting() && fabric.resident_hosts().degraded();
        self.evaluate(degraded, Instant::now())
    }

    fn evaluate(&self, degraded: bool, now: Instant) -> bool {
        if !degraded {
            self.converged.store(true, Ordering::Release);
            self.degraded_since.store(0, Ordering::Release);
            return true;
        }
        // 抖动窗口只对「曾经收敛过」的放置面有意义：冷启动从未成立过 quorum 时放行，
        // 等于把流量导向一个对 Resident 与 Cron 只会返回 Unavailable 的进程。
        if !self.converged.load(Ordering::Acquire) {
            return false;
        }
        let stamp = self.stamp(now);
        let first = match self.degraded_since.compare_exchange(
            0,
            stamp,
            Ordering::AcqRel,
            Ordering::Acquire,
        ) {
            Ok(_) => stamp,
            Err(existing) => existing,
        };
        stamp.saturating_sub(first) < self.grace_millis.load(Ordering::Acquire)
    }

    fn stamp(&self, now: Instant) -> u64 {
        u64::try_from(now.saturating_duration_since(self.origin).as_millis())
            .unwrap_or(u64::MAX - 1)
            .saturating_add(1)
    }

    #[cfg(test)]
    pub(crate) fn set_grace(&self, grace: Duration) {
        self.grace_millis.store(millis(grace), Ordering::Release);
    }
}

fn millis(value: Duration) -> u64 {
    u64::try_from(value.as_millis()).unwrap_or(u64::MAX)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_degraded_placement_only_fails_readiness_after_the_grace_window() {
        let readiness = PlacementReadiness::new();
        readiness.set_grace(Duration::from_millis(200));
        let start = readiness.origin;
        assert!(readiness.evaluate(false, start));
        assert!(readiness.evaluate(true, start));
        assert!(readiness.evaluate(true, start + Duration::from_millis(100)));
        assert!(!readiness.evaluate(true, start + Duration::from_millis(300)));
    }

    /// 冷启动的 degraded 不是抖动：seeds 非空时 quorum 要 >= 2，第一次收敛前放行 readiness
    /// 会让 k8s 把 Pod 加进 endpoint，而它对每个 Resident 调用都只会返回 Unavailable。
    #[test]
    fn cold_start_degraded_is_not_ready_before_the_first_convergence() {
        let readiness = PlacementReadiness::new();
        readiness.set_grace(Duration::from_millis(200));
        let start = readiness.origin;
        assert!(!readiness.evaluate(true, start));
        assert!(readiness.evaluate(false, start + Duration::from_millis(10)));
        assert!(readiness.evaluate(true, start + Duration::from_millis(20)));
        assert!(!readiness.evaluate(true, start + Duration::from_millis(300)));
    }

    #[tokio::test]
    async fn a_placement_hosting_process_without_candidates_stops_declaring_readiness() {
        use crate::{InternalFabricConfig, NodeCapabilities};
        use std::sync::atomic::Ordering as AtomicOrdering;

        let mut config = InternalFabricConfig::with_ephemeral_ports().expect("config");
        config.capabilities = NodeCapabilities::PUBLIC_CONNECTIONS;
        let runtime = super::super::boot_runtime(config, 1, Duration::from_secs(30), None)
            .await
            .expect("runtime");
        runtime.ready.store(true, AtomicOrdering::SeqCst);
        assert!(runtime.is_ready());

        runtime.fabric.set_resident_hosting(true);
        assert!(runtime.is_ready(), "抖动窗口内不翻转 readiness");

        runtime.placement_readiness.set_grace(Duration::ZERO);
        assert!(!runtime.is_ready());
        assert!(runtime
            .render_metrics()
            .lines()
            .any(|line| line == "kxed_placement_readiness 0"));

        runtime.fabric.set_resident_hosting(false);
        assert!(runtime.is_ready());
        runtime.shutdown().await.expect("shutdown");
    }

    #[test]
    fn recovery_restarts_the_grace_window_instead_of_latching() {
        let readiness = PlacementReadiness::new();
        readiness.set_grace(Duration::from_millis(50));
        let start = readiness.origin;
        assert!(readiness.evaluate(false, start));
        assert!(readiness.evaluate(true, start));
        assert!(!readiness.evaluate(true, start + Duration::from_millis(100)));
        assert!(readiness.evaluate(false, start + Duration::from_millis(110)));
        assert!(readiness.evaluate(true, start + Duration::from_millis(120)));
        assert!(!readiness.evaluate(true, start + Duration::from_millis(200)));
    }
}
