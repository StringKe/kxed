//! 受管周期/唤醒 Outbox Worker 循环模板：自动接入 `PluginStopToken` 停机与 `BackgroundDrain` 预排空暂停/恢复及 `in_flight` 追踪。

use super::{BackoffSchedule, ManagedRoundOutcome};
use futures_util::future::BoxFuture;
use kxed_core::plugin::{BackgroundDrain, PluginStopToken};
use kxed_utils::log_gate::LogWindow;
use std::fmt::Display;
use std::future::Future;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::Notify;

/// 受管周期/唤醒 Worker 循环配置。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct ManagedWorkerConfig {
    /// 空闲时的兜底轮询间隔（默认 3 秒）。
    pub poll_interval: Duration,
    /// 轮次失败或停滞时的指数退避计划（默认 500ms 起步、30s 封顶）。
    pub error_backoff: BackoffSchedule,
}

impl Default for ManagedWorkerConfig {
    fn default() -> Self {
        Self {
            poll_interval: Duration::from_secs(3),
            error_backoff: BackoffSchedule::new(
                Duration::from_millis(500),
                Duration::from_secs(30),
            ),
        }
    }
}

impl ManagedWorkerConfig {
    #[must_use]
    pub fn with_poll_interval(mut self, interval: Duration) -> Self {
        self.poll_interval = interval.max(Duration::from_millis(10));
        self
    }

    #[must_use]
    pub fn with_error_backoff(mut self, backoff: BackoffSchedule) -> Self {
        self.error_backoff = backoff;
        self
    }
}

/// 运行受管 Outbox/周期 Worker 循环：响应 `BackgroundDrain` 暂停/恢复并持 `BackgroundBatchGuard` 计数 `in_flight`，
/// 汇合本地 `local_wake`、外部异步唤醒与 `poll_interval` 兜底；`Busy` 立即续跑，`Stalled`/错误按 `error_backoff` 退避。
#[allow(clippy::too_many_arguments)]
pub async fn run_managed_worker_loop<E, RunRound, ExternalWake, ExternalWakeFut>(
    worker_name: &'static str,
    config: ManagedWorkerConfig,
    stop: &PluginStopToken,
    drain: &BackgroundDrain,
    local_wake: Arc<Notify>,
    mut wait_external_wake: ExternalWake,
    mut run_round: RunRound,
) where
    E: Display,
    RunRound: FnMut() -> BoxFuture<'static, Result<ManagedRoundOutcome, E>>,
    ExternalWake: FnMut() -> ExternalWakeFut,
    ExternalWakeFut: Future<Output = ()>,
{
    let failed_log = LogWindow::new(Duration::from_secs(30));
    let mut failures = 0_u32;

    while !stop.is_cancelled() {
        if drain.is_draining() {
            tokio::select! {
                biased;
                () = stop.cancelled() => break,
                () = drain.wait_resumed() => continue,
            }
        }

        let Some(guard) = drain.try_enter_batch() else {
            continue;
        };
        let outcome = run_round().await;
        drop(guard);

        let busy = match outcome {
            Ok(ManagedRoundOutcome::Busy) => {
                failures = 0;
                true
            }
            Ok(ManagedRoundOutcome::Idle) => {
                failures = 0;
                false
            }
            Ok(ManagedRoundOutcome::Stalled) => {
                failures = failures.saturating_add(1);
                false
            }
            Err(error) => {
                failures = failures.saturating_add(1);
                if let Some(suppressed) = failed_log.admit_now() {
                    tracing::warn!(
                        error = %error,
                        suppressed,
                        "{worker_name} managed worker round failed"
                    );
                }
                false
            }
        };

        if busy {
            continue;
        }

        let pause = match failures {
            0 => config.poll_interval,
            count => config.error_backoff.delay_for_attempt(count),
        };
        tokio::select! {
            biased;
            () = stop.cancelled() => break,
            () = drain.draining() => {}
            () = local_wake.notified(), if failures == 0 => {}
            () = wait_external_wake(), if failures == 0 => {}
            () = tokio::time::sleep(pause) => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{run_managed_worker_loop, ManagedWorkerConfig};
    use crate::outbox::ManagedRoundOutcome;
    use kxed_core::plugin::{BackgroundDrain, PluginStopSignal};
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;
    use std::time::Duration;
    use tokio::sync::Notify;

    #[tokio::test]
    async fn pauses_during_background_drain_and_resumes_on_wake() {
        let (stop_signal, stop) = PluginStopSignal::new();
        let drain = BackgroundDrain::new();
        let wake = Arc::new(Notify::new());
        let runs = Arc::new(AtomicUsize::new(0));
        let in_flight_seen = Arc::new(AtomicUsize::new(0));

        let task = tokio::spawn({
            let stop = stop.clone();
            let drain = drain.clone();
            let wake = Arc::clone(&wake);
            let runs = Arc::clone(&runs);
            let in_flight_seen = Arc::clone(&in_flight_seen);
            async move {
                let drain_in_round = drain.clone();
                run_managed_worker_loop::<String, _, _, _>(
                    "test-worker",
                    ManagedWorkerConfig::default().with_poll_interval(Duration::from_secs(10)),
                    &stop,
                    &drain,
                    wake,
                    std::future::pending,
                    move || {
                        let runs = Arc::clone(&runs);
                        let in_flight_seen = Arc::clone(&in_flight_seen);
                        let drain = drain_in_round.clone();
                        Box::pin(async move {
                            in_flight_seen.store(drain.in_flight(), Ordering::SeqCst);
                            runs.fetch_add(1, Ordering::SeqCst);
                            Ok(ManagedRoundOutcome::Idle)
                        })
                    },
                )
                .await;
            }
        });

        tokio::time::timeout(Duration::from_secs(2), async {
            while runs.load(Ordering::SeqCst) < 1 {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .expect("first round should run");
        assert_eq!(in_flight_seen.load(Ordering::SeqCst), 1);

        drain.begin_drain();
        tokio::time::sleep(Duration::from_millis(30)).await;
        wake.notify_one();
        tokio::time::sleep(Duration::from_millis(40)).await;
        assert_eq!(
            runs.load(Ordering::SeqCst),
            1,
            "worker must stay paused while draining"
        );

        assert!(drain.cancel_drain());
        tokio::time::timeout(Duration::from_secs(2), async {
            while runs.load(Ordering::SeqCst) < 2 {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .expect("worker should resume after cancel_drain");

        stop_signal.cancel();
        tokio::time::timeout(Duration::from_secs(2), task)
            .await
            .expect("worker should stop cleanly")
            .unwrap();
    }
}
