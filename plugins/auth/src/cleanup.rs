use crate::{AuthConfig, AuthGuards, AuthSessions};
use std::sync::Arc;
use std::time::Duration;
use tokio::time::Instant;

const FIRST_RETRY: Duration = Duration::from_secs(1);

/// 每个 guard 按自己的 `cleanup_interval_seconds` 清理；readiness 取各 guard 最近一次清理的结果。
pub(crate) struct Janitor {
    guards: Vec<Scheduled>,
}

struct Scheduled {
    sessions: Arc<AuthSessions>,
    interval: Duration,
    batch: usize,
    due: Instant,
    retry: Duration,
    failed: bool,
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
                    failed: false,
                }
            })
            .collect();
        (!guards.is_empty()).then_some(Self { guards })
    }

    pub(crate) fn next_due(&self) -> Instant {
        self.guards
            .iter()
            .map(|guard| guard.due)
            .min()
            .unwrap_or_else(Instant::now)
    }

    /// 清理到期的 guard，返回全部 guard 最近一次清理是否都成功。
    /// 删满一批说明还有积压，该 guard 立即再次到期；下一批经调用方的 stop 检查后执行。
    /// 失败按指数退避重试（上限为间隔），存储恢复后 readiness 不必等满一个间隔。
    pub(crate) async fn run_due(&mut self) -> bool {
        let now = Instant::now();
        for guard in &mut self.guards {
            if guard.due <= now {
                let result = guard.sessions.prune(guard.batch).await;
                if let Err(error) = &result {
                    tracing::warn!(%error, "auth session cleanup failed");
                }
                guard.failed = result.is_err();
                guard.due = match result {
                    Ok(deleted) if deleted >= guard.batch as u64 => Instant::now(),
                    Ok(_) => Instant::now() + guard.interval,
                    Err(_) => Instant::now() + guard.retry,
                };
                guard.retry = if guard.failed {
                    (guard.retry * 2).min(guard.interval)
                } else {
                    FIRST_RETRY.min(guard.interval)
                };
            }
        }
        self.guards.iter().all(|guard| !guard.failed)
    }
}
