use crate::plugin::AppState;
use crate::server::wait_for_watch;
use kxed_runtime::fabric::{DegradedReason, FabricHandle};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant};
use tokio::sync::watch;
use tokio::task::JoinHandle;

/// 放置面 degraded 是集群事件：滚动更新、gossip 收敛和短暂分区都会制造秒级抖动；readiness 只在连续 degraded 超过这个窗口后才翻转，否则探针会在正常收敛期间反复摘挂流量。
pub(crate) const PLACEMENT_DEGRADED_GRACE: Duration = Duration::from_secs(30);

/// degraded 由 probe TTL 等随时间变化的事实决定，没有可订阅的变化事件；按固定周期采样，窗口的起点与恢复不依赖 /readyz 或 /metrics 何时被抓取。
pub(crate) const PLACEMENT_SAMPLE_INTERVAL: Duration = Duration::from_millis(500);

pub(crate) fn spawn_placement_sampler(
    readiness: Arc<PlacementReadiness>,
    fabric: FabricHandle,
    state: AppState,
    mut shutdown: watch::Receiver<bool>,
) -> JoinHandle<()> {
    tokio::spawn(async move {
        loop {
            readiness.is_ready(&fabric);
            readiness.takeover_ready(&fabric, takeover_settled(&state));
            tokio::select! {
                () = wait_for_watch(&mut shutdown) => break,
                () = tokio::time::sleep(PLACEMENT_SAMPLE_INTERVAL) => {}
            }
        }
    })
}

/// 本进程 `ResidentService` 的接管门控是否已放行；还没有注册 Resident 能力时为 `None`。
pub(crate) fn takeover_settled(state: &AppState) -> Option<bool> {
    state
        .get::<kxed_runtime::resident::ResidentService>()
        .map(|service| service.placement_metrics_snapshot().takeover_settled)
}

pub(crate) struct PlacementReadiness {
    origin: Instant,
    grace_ms: AtomicU64,
    degraded_since: AtomicU64,
    converged: AtomicBool,
    takeover_seen: AtomicBool,
}

impl PlacementReadiness {
    pub(crate) fn new() -> Self {
        Self {
            origin: Instant::now(),
            grace_ms: AtomicU64::new(millis(PLACEMENT_DEGRADED_GRACE)),
            degraded_since: AtomicU64::new(0),
            converged: AtomicBool::new(false),
            takeover_seen: AtomicBool::new(false),
        }
    }

    /// 承载 Resident 的进程在接管门控首次放行前不声明 ready：此前它对冷激活返回 `Unavailable`，且冷启动无法排除存在冻结前任的可能；首次放行后状态单调锁存，后续租约恢复不触发摘流。
    pub(crate) fn takeover_ready(&self, fabric: &FabricHandle, settled: Option<bool>) -> bool {
        self.evaluate_takeover(fabric.is_resident_hosting(), settled)
    }

    fn evaluate_takeover(&self, hosting: bool, settled: Option<bool>) -> bool {
        if !hosting || self.takeover_seen.load(Ordering::Acquire) {
            return true;
        }
        match settled {
            Some(true) => {
                self.takeover_seen.store(true, Ordering::Release);
                true
            }
            Some(false) => false,
            None => true,
        }
    }

    /// 只有声明承载放置的进程才把放置面纳入 readiness：不承载 Resident 的进程候选集恒为空，degraded 对它没有含义，接进 readiness 会让每个普通 backend 进程永远 not ready。
    pub(crate) fn is_ready(&self, fabric: &FabricHandle) -> bool {
        let degraded = fabric.is_resident_hosting()
            && blocks_readiness(fabric.resident_hosts().degraded_reason());
        self.evaluate(degraded, Instant::now())
    }

    fn evaluate(&self, degraded: bool, now: Instant) -> bool {
        if !degraded {
            self.converged.store(true, Ordering::Release);
            self.degraded_since.store(0, Ordering::Release);
            return true;
        }
        // 抖动宽限期仅适用于已完成首次收敛的放置面：冷启动尚未达成 quorum 时若直接放行，会把流量导入对 Resident 与 Cron 返回 `Unavailable` 的节点。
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
        stamp.saturating_sub(first) < self.grace_ms.load(Ordering::Acquire)
    }

    fn stamp(&self, now: Instant) -> u64 {
        u64::try_from(now.saturating_duration_since(self.origin).as_millis())
            .unwrap_or(u64::MAX - 1)
            .saturating_add(1)
    }

    #[cfg(test)]
    pub(crate) fn set_grace(&self, grace: Duration) {
        self.grace_ms.store(millis(grace), Ordering::Release);
    }
}

/// 超过活进程上限只让放置面 fail-closed，其余协议面照常服务；摘掉 readiness 会让第 33 个进程上线就打掉整个集群的入口流量。
fn blocks_readiness(reason: Option<DegradedReason>) -> bool {
    reason.is_some_and(|reason| reason != DegradedReason::OverLimit)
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

    /// 冷启动的 degraded 不是抖动：seeds 非空时 quorum 要 >= 2，第一次收敛前放行 readiness 会让 k8s 把 Pod 加进 endpoint，而它对每个 Resident 调用都只会返回 Unavailable。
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

    #[test]
    fn exceeding_the_node_limit_does_not_block_readiness_but_other_reasons_do() {
        assert!(!blocks_readiness(None));
        assert!(!blocks_readiness(Some(DegradedReason::OverLimit)));
        for reason in [
            DegradedReason::Quorum,
            DegradedReason::Empty,
            DegradedReason::QuorumUndersized,
        ] {
            assert!(blocks_readiness(Some(reason)), "{reason:?}");
        }
    }

    #[tokio::test]
    async fn a_placement_hosting_process_without_candidates_stops_declaring_readiness() {
        use kxed_runtime::fabric::{FabricSettings as InternalFabricConfig, ProcessCapabilities};
        use std::sync::atomic::Ordering as AtomicOrdering;

        let mut config = InternalFabricConfig::with_ephemeral_ports().expect("config");
        config.capabilities = ProcessCapabilities::PUBLIC_CONNECTIONS;
        let runtime = super::super::boot_runtime(config, 1, Duration::from_secs(30), None)
            .await
            .expect("runtime");
        runtime.ready.store(true, AtomicOrdering::SeqCst);
        assert!(runtime.is_ready());

        runtime.fabric.set_resident_hosting(true);
        assert!(runtime.is_ready(), "抖动窗口内不翻转 readiness");

        runtime.placement_readiness.set_grace(Duration::ZERO);
        assert!(!runtime.is_ready());
        assert!(
            runtime
                .render_metrics()
                .lines()
                .any(|line| line == "kxed_placement_readiness 0")
        );

        runtime.fabric.set_resident_hosting(false);
        assert!(runtime.is_ready());
        runtime.shutdown().await.expect("shutdown");
    }

    /// 两次探针之间的恢复没有被 /readyz 看到，也必须重新开始窗口，否则多段短抖动会被累计成一次长 degraded。
    #[tokio::test]
    async fn a_recovery_between_probes_restarts_the_grace_window() {
        use kxed_runtime::fabric::{FabricSettings as InternalFabricConfig, ProcessCapabilities};
        use std::sync::atomic::Ordering as AtomicOrdering;

        let mut config = InternalFabricConfig::with_ephemeral_ports().expect("config");
        config.capabilities = ProcessCapabilities::PUBLIC_CONNECTIONS;
        let runtime = super::super::boot_runtime(config, 1, Duration::from_secs(30), None)
            .await
            .expect("runtime");
        runtime.ready.store(true, AtomicOrdering::SeqCst);
        runtime
            .placement_readiness
            .set_grace(Duration::from_secs(1));
        assert!(runtime.is_ready());

        runtime.fabric.set_resident_hosting(true);
        assert!(runtime.is_ready());
        runtime.fabric.set_resident_hosting(false);
        tokio::time::sleep(Duration::from_millis(1500)).await;
        runtime.fabric.set_resident_hosting(true);
        assert!(runtime.is_ready(), "新一段 degraded 从零计时");
        runtime.shutdown().await.expect("shutdown");
    }

    #[test]
    fn a_hosting_process_is_not_ready_before_the_takeover_gate_first_opens() {
        let readiness = PlacementReadiness::new();
        assert!(!readiness.evaluate_takeover(true, Some(false)));
        assert!(!readiness.evaluate_takeover(true, Some(false)));
        assert!(readiness.evaluate_takeover(true, Some(true)));
    }

    /// 放行之后锁存：租约失效再恢复会让门控重新关闭一个接管跨度，但 LB 不因此摘流。
    #[test]
    fn the_takeover_gate_latches_once_it_opens() {
        let readiness = PlacementReadiness::new();
        assert!(readiness.evaluate_takeover(true, Some(true)));
        assert!(readiness.evaluate_takeover(true, Some(false)));
    }

    #[test]
    fn non_hosting_or_resident_less_processes_ignore_the_takeover_gate() {
        let readiness = PlacementReadiness::new();
        assert!(readiness.evaluate_takeover(false, Some(false)));
        assert!(readiness.evaluate_takeover(true, None));
        assert!(
            !readiness.evaluate_takeover(true, Some(false)),
            "非 hosting 与缺少 ResidentService 时的放行不锁存"
        );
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
