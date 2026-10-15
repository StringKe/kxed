//! Active 阶段的事件选择与两条独立时基。邮箱、`tick`、空闲截止与让出信号在
//! 同一个 `biased` select 里竞争，`&mut R` 的独占性因此对 `tick` 与 `handle`
//! 同时成立：任何时刻只有其中一个在跑。

use super::handle::{run_call, run_notify};
use super::{downcast, Envelope};
use crate::error::ResidentCallError;
use crate::metrics::{OwnerLog, ResidentMetrics};
use crate::ownership::ActivationGuard;
use crate::table::{ResidentEnvelope, ShutdownSignal};
use crate::{DeactivateReason, Resident, ResidentCtx};
use futures_util::future::OptionFuture;
use kxed_core::catch_handler_panic;
use std::time::Duration;
use tokio::sync::{mpsc, Notify};
use tokio::time::{Instant, Interval, MissedTickBehavior};
use tracing::Instrument as _;

#[cfg(test)]
mod tests;

/// 一次 select 的结论。`Shutdown`、`Relocate`、`Idle` 直接决定本次激活的结局；
/// `Tick` 与 `Exit` 回到 loop 顶部，`Exit` 的结局由顶部复核停用请求决定。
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
        // 上一次回调可能跑了很久，也可能整个进程刚从冻结里醒来：进入下一轮等待
        // 之前先复核，让出信号还没送达不代表归属还在。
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
                    _ = run_tick::<R>(resident, ctx, metrics) => {},
                }
                continue;
            }
            Event::Envelope(envelope) => envelope,
        };
        // 已经排进 inbox 的 envelope 不证明本次激活仍持有归属：投递与出队之间
        // 进程可能被冻结过一整个 takeover window，别的进程已经接管同一个实体。
        // 陈旧内存状态执行 handler 就是双 owner 服务，`fence` 只保护存储 CAS。
        match downcast::<R>(envelope) {
            Envelope::Stop { reply } => {
                let _ = reply.send(true);
                return DeactivateReason::Stopped;
            }
            Envelope::Notify { .. } if !guard.holds() => {
                metrics.record_mailbox_dropped();
                return ownership_lost(shutdown);
            }
            Envelope::Call(pending) if !guard.holds() => {
                pending.hand_back(ResidentCallError::Unavailable);
                return ownership_lost(shutdown);
            }
            // 调用方已超时或被取消：执行只会留下无人接收的副作用，还会让慢 handler
            // 把后面仍在等的调用一起拖到超时。
            Envelope::Call(pending) if pending.abandoned() => {
                metrics.record_call_abandoned();
            }
            Envelope::Notify { call, span, .. } => {
                if run_notify::<R>(resident, call, ctx, call_timeout, metrics)
                    .instrument(span)
                    .await
                {
                    return DeactivateReason::Interrupted;
                }
            }
            Envelope::Call(mut pending) => {
                let call = pending.begin();
                let span = pending.span();
                let (reply, interrupted) =
                    run_call::<R>(resident, call, ctx, call_timeout, metrics)
                        .instrument(span)
                        .await;
                pending.finish(reply);
                // 被取消的外部写入可能稍后才落地，同一 fence 挡不住它；换一次激活抬高 fence。
                if interrupted {
                    return DeactivateReason::Interrupted;
                }
            }
        }
        // 空闲时基只被真实调用推进。tick 分支绝不碰它，否则带 tick 的实体永远
        // 不会被空闲回收，`IDLE_TIMEOUT` 对它形同虚设。
        idle_at = idle_deadline(idle_timeout);
    }
}

/// `biased` 让让出信号与停用请求优先于邮箱与 tick：被判定迁移或已被抢占的实例
/// 继续处理已排队的调用，会把「标记即让出」的时限拉长到新 owner 已经激活之后。
/// 没有 tick / 没有空闲超时的实体对应分支恒不匹配，永久禁用。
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

/// tick 失败不停用实体：一次周期性业务错误让整个实体掉线是错的，调用方也
/// 观察不到它。panic 同样兜住——actor task 死掉会在表里留下一个不可达 slot。
async fn run_tick<R: Resident>(resident: &mut R, ctx: &ResidentCtx, metrics: &ResidentMetrics) {
    let _timer = metrics.start_tick();
    let name = R::NAME;
    match catch_handler_panic("resident", async { R::tick(resident, ctx).await }).await {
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

/// `MissedTickBehavior::Delay`：进程被节流或被一次长调用卡住之后补跑一串积压
/// 的 tick，只会让刚恢复的实体再被自己压垮。第一次 tick 也要等满一个间隔。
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

/// 空闲判定用循环外维护的绝对截止点，不是每轮重开的相对超时：只有真正收到
/// envelope 才前移，其余事件都不能延长一个实体的寿命。`Instant` 装不下的时长等价于常驻。
fn idle_deadline(idle_timeout: Duration) -> Option<Instant> {
    if idle_timeout.is_zero() {
        return None;
    }
    Instant::now().checked_add(idle_timeout)
}
