//! 激活态主循环：在同一 `biased` 选择器中调度控制信号、邮箱请求、空闲截止与周期 `tick`，`tick` 与 `handle` 严格互斥访问 `&mut R`。

use super::handle::{run_call, run_notify};
use super::{Envelope, downcast};
use crate::resident::error::ResidentCallError;
use crate::resident::metrics::{OwnerLog, ResidentMetrics};
use crate::resident::ownership::ActivationGuard;
use crate::resident::table::{ResidentEnvelope, ShutdownSignal};
use crate::resident::{DeactivateReason, Resident, ResidentCtx};
use futures_util::future::OptionFuture;
use kxed_core::catch_handler_panic;
use std::time::Duration;
use tokio::sync::{Notify, mpsc};
use tokio::time::{Instant, Interval, MissedTickBehavior};
use tracing::Instrument as _;

#[cfg(test)]
mod tests;

/// 一次 select 的结论。`Shutdown`、`Relocate`、`Idle` 直接决定本次激活的结局；`Tick` 与 `Exit` 回到 loop 顶部，`Exit` 的结局由顶部复核停用请求决定。
enum Event {
    Shutdown,
    Relocate,
    Exit,
    Idle,
    Tick,
    Envelope(ResidentEnvelope),
}

#[allow(clippy::too_many_arguments)]
pub(super) async fn active_loop<R: Resident>(
    resident: &mut R,
    ctx: &ResidentCtx,
    receiver: &mut mpsc::Receiver<ResidentEnvelope>,
    shutdown: &ShutdownSignal,
    relocate: &Notify,
    guard: &ActivationGuard,
    metrics: &ResidentMetrics,
    call_timeout: Duration,
    idle_timeout: Duration,
) -> DeactivateReason {
    let mut ticker = ticker_for(R::TICK_INTERVAL);
    let mut idle_at = idle_deadline(idle_timeout);
    loop {
        if ctx.superseded() {
            return DeactivateReason::Superseded;
        }
        if ctx.is_stopping() {
            return DeactivateReason::Stopped;
        }
        // 上一轮回调可能耗时较长或进程刚从冻结恢复，进入下一轮等待前先复核归属令牌。
        if !guard.holds() {
            return ownership_lost(shutdown);
        }
        let event = next_event(
            receiver,
            shutdown,
            relocate,
            ctx.exit_requested(),
            ticker.as_mut(),
            idle_at,
        )
        .await;
        let envelope = match event {
            Event::Shutdown => return DeactivateReason::Shutdown,
            Event::Relocate => return DeactivateReason::Relocated,
            Event::Exit => continue,
            Event::Idle => return DeactivateReason::Idle,
            Event::Tick if !guard.holds() => return ownership_lost(shutdown),
            Event::Tick => {
                // tick 可能一直等待外部事件，停用不能依赖业务 future 自行返回。
                let token = guard.token();
                tokio::select! {
                    biased;
                    _ = shutdown.notified() => return DeactivateReason::Shutdown,
                    _ = relocate.notified() => return DeactivateReason::Relocated,
                    _ = token.lost() => return ownership_lost(shutdown),
                    _ = Box::pin(run_tick::<R>(resident, ctx, metrics)) => {},
                }
                continue;
            }
            Event::Envelope(envelope) => envelope,
        };
        // 投递与出队之间进程可能发生冻结并丧失租约，`fence` 仅保护存储条件写，因此出队后仍须复核归属以防双活执行。
        match downcast::<R>(envelope) {
            Envelope::Stop { reply } => {
                let _ = reply.send(true);
                return DeactivateReason::Stopped;
            }
            Envelope::Notify { .. } if !guard.holds() => {
                metrics.record_mailbox_drop();
                return ownership_lost(shutdown);
            }
            Envelope::Call(pending) if !guard.holds() => {
                pending.hand_back(ResidentCallError::Unavailable);
                return ownership_lost(shutdown);
            }
            // 调用方已超时或取消，直接跳过以避免产生无人接收的副作用并阻塞后续排队调用。
            Envelope::Call(pending) if pending.abandoned() => {
                metrics.record_call_abandon();
            }
            Envelope::Notify { call, span, .. } => {
                if Box::pin(
                    run_notify::<R>(resident, call, ctx, call_timeout, metrics).instrument(span),
                )
                .await
                {
                    return DeactivateReason::Interrupted;
                }
            }
            Envelope::Call(mut pending) => {
                let call = pending.begin();
                let span = pending.span();
                let (reply, interrupted) = Box::pin(
                    run_call::<R>(resident, call, ctx, call_timeout, metrics).instrument(span),
                )
                .await;
                pending.finish(reply);
                // 被取消的外部写入可能稍后才落地，同一 fence 挡不住它；换一次激活抬高 fence。
                if interrupted {
                    return DeactivateReason::Interrupted;
                }
            }
        }
        // 空闲截止时刻仅在完成真实消息处理后前移，周期 `tick` 不刷新空闲计时。
        idle_at = idle_deadline(idle_timeout);
    }
}

/// `biased` 令停机、迁移与退出信号优先于邮箱与 `tick`，失去归属或被抢占的实例立即停止消费排队消息；未启用 `tick` 或空闲超时时对应分支恒不就绪。
async fn next_event(
    receiver: &mut mpsc::Receiver<ResidentEnvelope>,
    shutdown: &ShutdownSignal,
    relocate: &Notify,
    exit: &Notify,
    ticker: Option<&mut Interval>,
    idle_at: Option<Instant>,
) -> Event {
    let tick = OptionFuture::from(ticker.map(|ticker| ticker.tick()));
    let idle = OptionFuture::from(idle_at.map(tokio::time::sleep_until));
    tokio::select! {
        biased;
        _ = shutdown.notified() => Event::Shutdown,
        _ = relocate.notified() => Event::Relocate,
        _ = exit.notified() => Event::Exit,
        received = receiver.recv() => match received {
            Some(envelope) => Event::Envelope(envelope),
            None => Event::Idle,
        },
        Some(()) = idle => Event::Idle,
        Some(_) = tick => Event::Tick,
    }
}

/// drain 先置关停标记再撤销归属；没有标记的失效来自迁移、释放或租约过期。
fn ownership_lost(shutdown: &ShutdownSignal) -> DeactivateReason {
    if shutdown.requested() {
        DeactivateReason::Shutdown
    } else {
        DeactivateReason::Relocated
    }
}

/// 执行单次周期 `tick` 并捕获业务错误与 panic，记录指标与限频日志而不中断当前实体的激活状态。
async fn run_tick<R: Resident>(resident: &mut R, ctx: &ResidentCtx, metrics: &ResidentMetrics) {
    let _timer = metrics.start_tick();
    let name = R::NAME;
    match catch_handler_panic(("resident", R::NAME), async {
        R::tick(resident, ctx).await
    })
    .await
    {
        Ok(Ok(())) => metrics.record_tick(false),
        Ok(Err(_business)) => {
            metrics.record_tick(true);
            if let Some(suppressed) = metrics.admit_owner_log(name, OwnerLog::TickError) {
                tracing::warn!(
                    resident = name,
                    suppressed,
                    "resident tick returned an error"
                );
            }
        }
        Err(panic) => {
            metrics.record_tick(true);
            if let Some(suppressed) = metrics.admit_owner_log(name, OwnerLog::TickPanic) {
                let location = panic.location.as_deref();
                tracing::error!(
                    resident = name,
                    location,
                    suppressed,
                    "resident tick panicked"
                );
            }
        }
    }
}

/// 采用 `MissedTickBehavior::Delay` 避免节流或慢调用恢复后连续补跑积压 `tick`，首次触发同样等待完整间隔。
fn ticker_for(interval: Duration) -> Option<Interval> {
    if interval.is_zero() {
        return None;
    }
    // 直接实现 trait 的 consumer 可以写出 `Instant` 装不下的间隔，它等价于永不触发。
    let start = Instant::now().checked_add(interval)?;
    let mut ticker = tokio::time::interval_at(start, interval);
    ticker.set_missed_tick_behavior(MissedTickBehavior::Delay);
    Some(ticker)
}

/// 空闲判定维护循环外的绝对截止时刻，仅在收到真实信封后刷新；超出 `Instant` 表示范围的时长等价于常驻。
fn idle_deadline(idle_timeout: Duration) -> Option<Instant> {
    if idle_timeout.is_zero() {
        return None;
    }
    Instant::now().checked_add(idle_timeout)
}
