use super::authz_setup::AuthReadinessGate;
use crate::auth::{AuthConfig, AuthGuards, AuthSessions};
use kxed_core::audit::{Actor, within_actor};
use kxed_core::plugin::{HealthGate, HealthVerdict, PluginResult, PluginRun};
use std::sync::Arc;
use std::time::Duration;
use tokio::time::Instant;

const FIRST_RETRY: Duration = Duration::from_secs(1);
/// 清理失败后独立探测存储健康的固定周期，使就绪状态恢复不受清理指数退避拖延。
const HEALTH_PROBE: Duration = Duration::from_secs(1);

pub(super) struct Janitor {
    guards: Vec<Scheduled>,
}

struct Scheduled {
    sessions: Arc<AuthSessions>,
    interval: Duration,
    batch: usize,
    due: Instant,
    retry: Duration,
    probe: Option<Instant>,
    gate: HealthGate,
}

impl Janitor {
    pub(super) fn spawn_worker(
        ctx: &PluginRun,
        guards: &AuthGuards,
        config: &AuthConfig,
        readiness_gate: Arc<AuthReadinessGate>,
    ) -> PluginResult {
        let Some(mut janitor) = Self::new(guards, config) else {
            return Ok(());
        };
        let health = ctx.health();
        let stop = ctx.stop_token();
        let drain = ctx.background_drain();
        ctx.spawn_worker(
            "auth-session-cleanup",
            within_actor(Actor::janitor(), async move {
                loop {
                    if stop.is_cancelled() || drain.is_shutdown() {
                        break;
                    }
                    if drain.is_draining() {
                        tokio::select! {
                            biased;
                            _ = stop.cancelled() => break,
                            _ = drain.shutdown() => break,
                            _ = drain.wait_resumed() => {}
                        }
                        continue;
                    }
                    tokio::select! {
                        biased;
                        _ = stop.cancelled() => break,
                        _ = drain.shutdown() => break,
                        _ = drain.draining() => continue,
                        _ = tokio::time::sleep_until(janitor.next_due()) => {}
                    }
                    let Some(batch_guard) = drain.try_enter_batch() else {
                        continue;
                    };
                    // 停机信号到达时立即中断慢存储清理，避免挤占后续 Resident 停用预算；未完清理在下一次启动时继续。
                    let healthy = tokio::select! {
                        biased;
                        _ = stop.cancelled() => break,
                        healthy = janitor.run_due() => healthy,
                    };
                    drop(batch_guard);
                    readiness_gate.set_store_healthy(healthy, &health);
                }
                // service task 在插件 drain 取消 stop_token 前返回 Ok(()) 会被 TaskGroup 判为提前退出。
                stop.cancelled().await;
                Ok(())
            }),
        )
    }

    pub(super) fn new(guards: &AuthGuards, config: &AuthConfig) -> Option<Self> {
        let start = Instant::now();
        let guards: Vec<_> = guards
            .iter()
            .map(|sessions| {
                let stateful = config.stateful_of(sessions.guard());
                let interval = stateful.cleanup_interval;
                Scheduled {
                    sessions: sessions.clone(),
                    interval,
                    batch: stateful.cleanup_batch_size,
                    due: start + interval,
                    retry: FIRST_RETRY.min(interval),
                    probe: None,
                    gate: HealthGate::new(stateful.health_check_failure_threshold),
                }
            })
            .collect();
        (!guards.is_empty()).then_some(Self { guards })
    }

    pub(super) fn next_due(&self) -> Instant {
        self.guards
            .iter()
            .flat_map(|guard| [Some(guard.due), guard.probe])
            .flatten()
            .min()
            .unwrap_or_else(Instant::now)
    }

    /// 执行到期清理与故障 guard 的健康探测，返回是否全部 guard 均未处于降级态。
    /// 单批删满时立即连续调度下一批；仅健康探测失败计入 `HealthGate`，连续达到阈值降级，单次成功即恢复。
    pub(super) async fn run_due(&mut self) -> bool {
        let now = Instant::now();
        for guard in &mut self.guards {
            if guard.due <= now {
                guard.clean().await;
            }
            if guard.probe.is_some_and(|probe| probe <= now) {
                guard.check().await;
            }
        }
        self.guards.iter().all(|guard| !guard.gate.is_degraded())
    }
}

impl Scheduled {
    async fn clean(&mut self) {
        let result = self.sessions.prune(self.batch).await;
        if let Err(error) = &result {
            tracing::warn!(%error, "auth session cleanup failed");
        }
        let now = Instant::now();
        self.due = match result {
            Ok(deleted) if deleted >= self.batch as u64 => now,
            Ok(_) => now + self.interval,
            Err(_) => now + self.retry,
        };
        if result.is_ok() {
            self.retry = FIRST_RETRY.min(self.interval);
            self.probe = None;
            self.record(true);
        } else {
            self.retry = (self.retry * 2).min(self.interval);
            self.probe.get_or_insert(now + HEALTH_PROBE);
        }
    }

    async fn check(&mut self) {
        let result = self.sessions.health().await;
        match &result {
            Ok(()) => self.probe = None,
            Err(error) => {
                tracing::debug!(%error, "auth session store is still unavailable");
                self.probe = Some(Instant::now() + HEALTH_PROBE);
            }
        }
        self.record(result.is_ok());
    }

    fn record(&mut self, healthy: bool) {
        let guard = self.sessions.guard();
        match self.gate.record(healthy) {
            Some(HealthVerdict::NotReady) => {
                tracing::warn!(%guard, "auth session store keeps failing; readiness degraded");
            }
            Some(HealthVerdict::Ready) => {
                tracing::info!(%guard, "auth session store answered; readiness restored");
            }
            None => {}
        }
    }
}
