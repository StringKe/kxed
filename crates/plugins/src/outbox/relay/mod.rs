//! 统一 Outbox 后台 Relay 驱动循环：`Notify` 即时唤醒 + `poll_interval` 兜底 + 两段停机宽限与租约交还。

#[cfg(test)]
mod tests;

use super::OutboxRelayPolicy;
use futures_util::future::BoxFuture;
use kxed_core::plugin::{BackgroundDrain, PluginStopToken};
use kxed_utils::log_gate::LogWindow;
use std::fmt::Display;
use std::future::Future;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::{Notify, watch};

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
    pub fn is_stopping(&self) -> bool {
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

/// 运行轻量无宽限 Outbox Relay 循环（供 `domain_events` / `webhook` 使用）。
/// 每轮执行 `on_tick`，若执行中被取消则调用 `on_cancel_in_flight` 交还租约后退出，空闲时等待 `wake` 或 `poll_interval`。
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
        let cancelled = {
            let tick = on_tick();
            tokio::select! {
                () = &mut cancel => true,
                () = tick => false,
            }
        };
        if cancelled {
            on_cancel_in_flight().await;
            return;
        }
        tokio::select! {
            () = &mut cancel => return,
            () = wake.notified() => {}
            () = tokio::time::sleep(poll_interval) => {}
        }
    }
}

/// 运行支持 [`BackgroundDrain`] 暂停/恢复协调与停机还租的 Outbox Relay 循环（供 `domain_events` 等复用）。
/// 每轮进入活跃批次后调用 `prepare_round` 生成本轮上下文（如租约令牌），执行 `on_tick`；若执行期间收到停机信号，则调用 `on_cancel_in_flight` 交还租约后退出。
pub async fn run_relay_loop_with_drain<Ctx, Prepare, Tick, Surrender, SurrenderFut>(
    poll_interval: Duration,
    wake: Arc<Notify>,
    stop: PluginStopToken,
    drain: BackgroundDrain,
    mut prepare_round: Prepare,
    mut on_tick: Tick,
    mut on_cancel_in_flight: Surrender,
) where
    Prepare: FnMut() -> Ctx,
    Tick: for<'a> FnMut(&'a Ctx) -> BoxFuture<'a, ()>,
    Surrender: FnMut(Ctx) -> SurrenderFut,
    SurrenderFut: Future<Output = ()>,
{
    loop {
        if stop.is_cancelled() {
            return;
        }
        let Some(batch) = drain.try_enter_batch() else {
            tokio::select! {
                biased;
                () = stop.cancelled() => return,
                () = drain.wait_resumed() => continue,
            }
        };
        let round_ctx = prepare_round();
        let cancelled = {
            let tick = on_tick(&round_ctx);
            tokio::select! {
                () = stop.cancelled() => true,
                () = tick => false,
            }
        };
        if cancelled {
            on_cancel_in_flight(round_ctx).await;
            return;
        }
        drop(batch);
        tokio::select! {
            biased;
            () = stop.cancelled() => return,
            () = drain.draining() => {}
            () = wake.notified() => {}
            () = tokio::time::sleep(poll_interval) => {}
        }
    }
}

/// 运行带两段停机宽限（[`StopGate`]）、[`BackgroundDrain`] 预排空协调、满批续跑、连续失败指数退避与日志降噪的托管 Outbox Relay 循环。
/// 每轮前原子准入并持 `BackgroundBatchGuard` 计入 `in_flight`；中断时先释放进行中的 future 再调用 `on_interrupted`，满批时立即续跑。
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
    drain: &BackgroundDrain,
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
        let Some(batch) = drain.try_enter_batch() else {
            tokio::select! {
                biased;
                () = stop.cancelled() => break,
                () = drain.wait_resumed() => continue,
            }
        };
        if stop.is_cancelled() {
            drop(batch);
            break;
        }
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
                drop(batch);
                break;
            }
        };
        drop(batch);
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
            () = drain.draining() => {}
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
