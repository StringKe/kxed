//! 统一 Outbox 后台 Relay 驱动循环：`Notify` 即时唤醒 + `poll_interval` 兜底 + 两段停机宽限与租约交还。

use super::OutboxRelayPolicy;
use futures_util::future::BoxFuture;
use kxed_core::plugin::PluginStopToken;
use kxed_utils::log_gate::LogWindow;
use std::fmt::Display;
use std::future::Future;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::{watch, Notify};

/// stop 之后的两段期限：进行中的一轮最多运行到 `round`，交还租约最多等到 `release`。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StopBudget {
    round: Instant,
    release: Instant,
}

impl StopBudget {
    /// 构造两段停机预算，保证 `release` 不早于 `round`。
    pub fn new(round: Instant, release: Instant) -> Self {
        Self {
            round,
            release: release.max(round),
        }
    }

    /// 进行中轮次的截止时刻。
    pub fn round(&self) -> Instant {
        self.round
    }

    /// 交还租约的截止时刻。
    pub fn release(&self) -> Instant {
        self.release
    }
}

/// 托管 Outbox Relay 的两段停机闸门：供 `drain` 发布 [`StopBudget`]，供循环等待轮次宽限与还租截止时刻。
#[derive(Debug)]
pub struct StopGate {
    deadline: watch::Sender<Option<StopBudget>>,
}

impl Default for StopGate {
    fn default() -> Self {
        Self::new()
    }
}

impl StopGate {
    /// 创建尚未触发停机预算的闸门。
    pub fn new() -> Self {
        Self {
            deadline: watch::channel(None).0,
        }
    }

    /// 发布两段停机期限：进行中的一轮最多运行到 `round`，交还租约最多等到 `release`。
    pub fn stop_by(&self, round: Instant, release: Instant) {
        self.deadline
            .send_replace(Some(StopBudget::new(round, release)));
    }

    /// 是否已进入停机阶段（用于拒绝手动推进领取新租约）。
    pub fn stopping(&self) -> bool {
        self.deadline.borrow().is_some()
    }

    /// 等待 `stop` 触发后开始计时；宽限取 `stop_by` 与本轮 `fallback` 中较早的一个。
    pub async fn wait_round_grace(&self, stop: &PluginStopToken, fallback: Instant) {
        stop.cancelled().await;
        let mut published = self.deadline.subscribe();
        let until = tokio::select! {
            biased;
            Ok(budget) = published.wait_for(Option::is_some) => {
                (*budget).map_or(fallback, |budget| budget.round().min(fallback))
            }
            () = tokio::time::sleep_until(fallback.into()) => fallback,
        };
        tokio::time::sleep_until(until.into()).await;
    }

    /// 空闲时收到 stop 可能早于 drain 调用 `stop_by`：等待期限发布，发布后以 `release` 为界，否则回落到 `fallback`。
    pub async fn wait_release_deadline(&self, fallback: Instant) {
        let mut published = self.deadline.subscribe();
        let until = tokio::select! {
            biased;
            Ok(budget) = published.wait_for(Option::is_some) => {
                (*budget).map_or(fallback, |budget| budget.release())
            }
            () = tokio::time::sleep_until(fallback.into()) => fallback,
        };
        tokio::time::sleep_until(until.into()).await;
    }
}

/// 单轮托管 Relay 的结果分类，供 [`run_managed_relay_loop`] 驱动满批续跑与失败退避。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ManagedRoundOutcome {
    /// 本轮已填满批量且健康，立即继续下一轮。
    Busy,
    /// 本轮正常完成但未满批，按 `poll_interval`（或外部唤醒）等待下一轮。
    Idle,
    /// 本轮虽未报错但出现投递面不可用/停滞，按连续失败计数进入退避。
    Stalled,
}

/// 运行一轮 Outbox Relay 的统一后台循环（轻量无宽限版本，供 `domain_events` / `webhook` 使用）。
///
/// - 每轮执行 `on_tick`；
/// - 若 `cancel` 在本轮执行期间触发，则中断当前轮并调用 `on_cancel_in_flight` 交还租约后退出；
/// - 空闲时等待 `wake` 即时唤醒或 `poll_interval` 兜底。
pub async fn run_relay_loop<Cancel, Tick, TickFut, Surrender, SurrenderFut>(
    poll_interval: Duration,
    wake: Arc<Notify>,
    cancel: Cancel,
    mut on_tick: Tick,
    mut on_cancel_in_flight: Surrender,
) where
    Cancel: Future<Output = ()>,
    Tick: FnMut() -> TickFut,
    TickFut: Future<Output = ()>,
    Surrender: FnMut() -> SurrenderFut,
    SurrenderFut: Future<Output = ()>,
{
    tokio::pin!(cancel);
    loop {
        tokio::select! {
            biased;
            () = &mut cancel => return,
            () = async {} => {}
        }
        let tick = on_tick();
        tokio::select! {
            () = &mut cancel => {
                on_cancel_in_flight().await;
                return;
            }
            () = tick => {}
        }
        tokio::select! {
            () = &mut cancel => return,
            () = wake.notified() => {}
            () = tokio::time::sleep(poll_interval) => {}
        }
    }
}

/// 运行带两段停机宽限（[`StopGate`]）、满批续跑、连续失败指数退避与日志降噪的托管 Outbox Relay 循环。
///
/// - 每轮先调用 `prepare_round(started)` 准备本轮上下文 `Ctx`，再在 `stop_gate.wait_round_grace` 监控下执行 `run_round(&mut ctx)`；
/// - 若在轮次进行中被停机宽限中断，先 `drop` 进行中的 future，再调用 `on_interrupted(ctx)` 并退出循环；
/// - 连续出错或返回 [`ManagedRoundOutcome::Stalled`] 时递增失败计数，按 `policy.backoff(failures)` 退避且退避期间忽略外部唤醒；
/// - 返回 [`ManagedRoundOutcome::Busy`] 时清零失败计数并立即进入下一轮。
#[allow(clippy::too_many_arguments)]
pub async fn run_managed_relay_loop<
    Ctx,
    E,
    Prepare,
    RunRound,
    OnError,
    OnInterrupted,
    InterruptFut,
    Wake,
    WakeFut,
>(
    relay_name: &'static str,
    policy: OutboxRelayPolicy,
    stop: &PluginStopToken,
    stop_gate: &StopGate,
    failed_log: &LogWindow,
    mut prepare_round: Prepare,
    mut run_round: RunRound,
    mut on_error: OnError,
    mut on_interrupted: OnInterrupted,
    mut wait_wake: Wake,
) where
    E: Display,
    Prepare: FnMut(Instant) -> Ctx,
    RunRound: for<'a> FnMut(&'a mut Ctx) -> BoxFuture<'a, Result<ManagedRoundOutcome, E>>,
    OnError: FnMut(Ctx),
    OnInterrupted: FnMut(Ctx) -> InterruptFut,
    InterruptFut: Future<Output = ()>,
    Wake: FnMut() -> WakeFut,
    WakeFut: Future<Output = ()>,
{
    let mut failures = 0_u32;
    while !stop.is_cancelled() {
        let started = Instant::now();
        let mut ctx = prepare_round(started);
        let fallback = started + policy.round_budget();
        let outcome = {
            let mut round = run_round(&mut ctx);
            tokio::select! {
                biased;
                result = &mut round => Some(result),
                () = stop_gate.wait_round_grace(stop, fallback) => None,
            }
        };
        let busy = match outcome {
            Some(Ok(ManagedRoundOutcome::Busy)) => {
                failures = 0;
                true
            }
            Some(Ok(ManagedRoundOutcome::Idle)) => {
                failures = 0;
                false
            }
            Some(Ok(ManagedRoundOutcome::Stalled)) => {
                failures = failures.saturating_add(1);
                false
            }
            Some(Err(error)) => {
                failures = failures.saturating_add(1);
                if let Some(suppressed) = failed_log.admit_now() {
                    tracing::warn!(error = %error, suppressed, "{relay_name} relay round failed");
                }
                on_error(ctx);
                false
            }
            None => {
                tracing::warn!("{relay_name} relay stopped before its round finished");
                on_interrupted(ctx).await;
                break;
            }
        };
        if busy {
            continue;
        }
        let pause = match failures {
            0 => policy.poll_interval,
            count => policy.backoff(count),
        };
        tokio::select! {
            biased;
            () = stop.cancelled() => break,
            () = wait_wake(), if failures == 0 => {}
            () = tokio::time::sleep(pause) => {}
        }
    }
}

/// 受 `deadline` 约束的通用还租执行器：超时或出错时经 `log_window` 限频记录 warn，不阻塞停机。
pub async fn surrender_with_deadline<F, E>(
    surrender: F,
    deadline: impl Future<Output = ()>,
    log_window: &LogWindow,
    relay_name: &'static str,
) where
    F: Future<Output = Result<(), E>>,
    E: Display,
{
    let error = tokio::select! {
        biased;
        result = surrender => match result {
            Ok(()) => return,
            Err(error) => error.to_string(),
        },
        () = deadline => "release deadline elapsed".to_owned(),
    };
    if let Some(suppressed) = log_window.admit_now() {
        tracing::warn!(
            error = %error,
            suppressed,
            "{relay_name} relay could not release its leases"
        );
    }
}

#[cfg(test)]
mod tests {
    use super::{
        run_managed_relay_loop, surrender_with_deadline, ManagedRoundOutcome, StopBudget, StopGate,
    };
    use crate::outbox::{BackoffSchedule, OutboxRelayPolicy};
    use kxed_core::plugin::PluginStopSignal;
    use kxed_utils::log_gate::LogWindow;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    fn test_policy() -> OutboxRelayPolicy {
        OutboxRelayPolicy::new(
            Duration::from_millis(20),
            10,
            5,
            Duration::from_millis(200),
            BackoffSchedule::new(Duration::from_millis(20), Duration::from_millis(80)),
        )
    }

    #[test]
    fn stop_budget_clamps_release_to_round() {
        let now = Instant::now();
        let later = now + Duration::from_secs(5);
        let budget = StopBudget::new(later, now);
        assert_eq!(budget.round(), later);
        assert_eq!(budget.release(), later);
    }

    #[tokio::test]
    async fn managed_loop_continues_immediately_when_busy_and_interrupts_on_stop() {
        let (signal, stop) = PluginStopSignal::new();
        let gate = Arc::new(StopGate::new());
        let log = LogWindow::default_window();
        let rounds = Arc::new(AtomicUsize::new(0));
        let interrupted = Arc::new(AtomicUsize::new(0));

        let stop_for_task = stop.clone();
        let gate_for_task = Arc::clone(&gate);
        let rounds_for_task = Arc::clone(&rounds);
        let interrupted_for_task = Arc::clone(&interrupted);

        let handle = tokio::spawn(async move {
            run_managed_relay_loop(
                "test",
                test_policy(),
                &stop_for_task,
                &gate_for_task,
                &log,
                |started| started,
                |_| {
                    let count = rounds_for_task.fetch_add(1, Ordering::SeqCst);
                    Box::pin(async move {
                        if count == 0 {
                            Ok::<_, &'static str>(ManagedRoundOutcome::Busy)
                        } else {
                            std::future::pending::<Result<ManagedRoundOutcome, &'static str>>()
                                .await
                        }
                    })
                },
                |_| {},
                |_| {
                    let interrupted = Arc::clone(&interrupted_for_task);
                    async move {
                        interrupted.fetch_add(1, Ordering::SeqCst);
                    }
                },
                std::future::pending::<()>,
            )
            .await;
        });

        tokio::time::sleep(Duration::from_millis(25)).await;
        assert_eq!(rounds.load(Ordering::SeqCst), 2);
        let now = Instant::now();
        gate.stop_by(now + Duration::from_millis(10), now + Duration::from_millis(30));
        assert!(gate.stopping());
        signal.cancel();

        handle.await.expect("managed relay task finishes");
        assert_eq!(interrupted.load(Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn surrender_with_deadline_returns_when_deadline_elapses() {
        let log = LogWindow::default_window();
        let started = Instant::now();
        surrender_with_deadline(
            std::future::pending::<Result<(), &'static str>>(),
            tokio::time::sleep(Duration::from_millis(15)),
            &log,
            "test",
        )
        .await;
        assert!(started.elapsed() < Duration::from_millis(200));
    }
}
