use crate::{AuthConfig, AuthGuards, AuthSessions};
use kxed_core::plugin::{HealthGate, HealthVerdict};
use std::sync::Arc;
use std::time::Duration;
use tokio::time::Instant;

const FIRST_RETRY: Duration = Duration::from_secs(1);
/// 清理失败后探测存储健康的周期。清理重试按指数退避涨到间隔，readiness 的恢复不跟着它等。
const HEALTH_PROBE: Duration = Duration::from_secs(1);

/// 每个 guard 按自己的 `cleanup_interval_seconds` 清理；readiness 取各 guard 存储是否可用。
pub(crate) struct Janitor {
    guards: Vec<Scheduled>,
}

struct Scheduled {
    sessions: Arc<AuthSessions>,
    interval: Duration,
    batch: usize,
    due: Instant,
    retry: Duration,
    /// 清理失败且之后的健康探测尚未成功时，下一次探测的时刻。
    probe: Option<Instant>,
    gate: HealthGate,
}

impl Janitor {
    pub(crate) fn new(guards: &AuthGuards, config: &AuthConfig) -> Option<Self> {
        let start = Instant::now();
        let guards: Vec<_> = guards
            .iter()
            .map(|sessions| {
                let stateful = config.stateful_for(sessions.guard().as_str());
                let interval = Duration::from_secs(stateful.cleanup_interval_seconds);
                Scheduled {
                    sessions: sessions.clone(),
                    interval,
                    batch: stateful.cleanup_batch_size,
                    due: start + interval,
                    retry: FIRST_RETRY.min(interval),
                    probe: None,
                    gate: HealthGate::new(stateful.health_failure_threshold),
                }
            })
            .collect();
        (!guards.is_empty()).then_some(Self { guards })
    }

    pub(crate) fn next_due(&self) -> Instant {
        self.guards
            .iter()
            .flat_map(|guard| [Some(guard.due), guard.probe])
            .flatten()
            .min()
            .unwrap_or_else(Instant::now)
    }

    /// 清理到期的 guard 并探测失败 guard 的存储，返回是否没有 guard 处于降级。
    /// 删满一批说明还有积压，该 guard 立即再次到期；下一批经调用方的 stop 检查后执行。
    /// 清理失败可能只是业务池被占满，只有探测失败计入 `HealthGate`：连续失败达到阈值才降级，一次成功即恢复。
    pub(crate) async fn run_due(&mut self) -> bool {
        let now = Instant::now();
        for guard in &mut self.guards {
            if guard.due <= now {
                guard.clean().await;
            }
            if guard.probe.is_some_and(|probe| probe <= now) {
                guard.check().await;
            }
        }
        self.guards.iter().all(|guard| !guard.gate.degraded())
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
