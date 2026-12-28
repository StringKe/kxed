//! 协作批次循环驱动状态机：保证等待阶段不持有 `BackgroundBatchGuard`，并遵守停机与排空的收尾顺序。

use super::{
    BatchLoopControl, BatchLoopCtx, BatchLoopOptions, BatchLoopSchedule, IntoBatchLoopControl,
};
use crate::plugin::{BackgroundDrain, PluginActivation, PluginStopToken};
use std::future::Future;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::Notify;
use tokio::time::{Instant, MissedTickBehavior};

const MIN_INTERVAL: Duration = Duration::from_millis(1);

pub(super) async fn drive<F, Fut, Out>(
    options: BatchLoopOptions,
    activation: PluginActivation,
    stop: PluginStopToken,
    drain: BackgroundDrain,
    mut run_batch: F,
) where
    F: FnMut(BatchLoopCtx) -> Fut,
    Fut: Future<Output = Out>,
    Out: IntoBatchLoopControl,
{
    if options.wait_for_activation && !wait_activation(&activation, &stop, &drain).await {
        return;
    }
    if !wait_initial_delay(options.initial_delay, &options.wake, &stop, &drain).await {
        return;
    }
    let mut interval = match options.schedule {
        BatchLoopSchedule::FixedRateSkip(period) => {
            let period = period.max(MIN_INTERVAL);
            let mut iv = tokio::time::interval_at(Instant::now() + period, period);
            iv.set_missed_tick_behavior(MissedTickBehavior::Skip);
            Some(iv)
        }
        BatchLoopSchedule::FixedDelay(_) => None,
    };

    loop {
        if is_terminal(&stop, &drain) {
            return;
        }
        if drain.is_draining() {
            if !wait_resumed(&stop, &drain).await {
                return;
            }
            if let Some(iv) = interval.as_mut() {
                iv.reset();
            }
            continue;
        }
        let Some(guard) = drain.try_enter_batch() else {
            continue;
        };
        if is_terminal(&stop, &drain) {
            drop(guard);
            return;
        }
        let batch_ctx = BatchLoopCtx {
            stop: stop.clone(),
            drain: drain.clone(),
        };
        let control = run_batch(batch_ctx).await.into_batch_loop_control();
        drop(guard);

        if is_terminal(&stop, &drain) || control == BatchLoopControl::Stop {
            return;
        }
        if drain.is_draining() {
            continue;
        }
        if control == BatchLoopControl::Immediate {
            tokio::task::yield_now().await;
            continue;
        }
        if !wait_between_batches(
            options.schedule,
            interval.as_mut(),
            &options.wake,
            &stop,
            &drain,
        )
        .await
        {
            return;
        }
    }
}

fn is_terminal(stop: &PluginStopToken, drain: &BackgroundDrain) -> bool {
    stop.is_cancelled() || drain.is_shutdown()
}

async fn wait_activation(
    activation: &PluginActivation,
    stop: &PluginStopToken,
    drain: &BackgroundDrain,
) -> bool {
    if is_terminal(stop, drain) {
        return false;
    }
    tokio::select! {
        biased;
        () = stop.cancelled() => false,
        () = drain.shutdown() => false,
        activated = activation.is_activated() => activated,
    }
}

async fn wait_initial_delay(
    delay: Duration,
    wake: &Option<Arc<Notify>>,
    stop: &PluginStopToken,
    drain: &BackgroundDrain,
) -> bool {
    if delay.is_zero() {
        return !is_terminal(stop, drain);
    }
    if is_terminal(stop, drain) {
        return false;
    }
    tokio::select! {
        biased;
        () = stop.cancelled() => false,
        () = drain.shutdown() => false,
        () = wait_wake(wake) => !is_terminal(stop, drain),
        () = tokio::time::sleep(delay) => !is_terminal(stop, drain),
    }
}

async fn wait_resumed(stop: &PluginStopToken, drain: &BackgroundDrain) -> bool {
    tokio::select! {
        biased;
        () = stop.cancelled() => false,
        () = drain.shutdown() => false,
        () = drain.wait_resumed() => !is_terminal(stop, drain),
    }
}

async fn wait_between_batches(
    schedule: BatchLoopSchedule,
    interval: Option<&mut tokio::time::Interval>,
    wake: &Option<Arc<Notify>>,
    stop: &PluginStopToken,
    drain: &BackgroundDrain,
) -> bool {
    match (schedule, interval) {
        (BatchLoopSchedule::FixedDelay(delay), _) => {
            let delay = delay.max(MIN_INTERVAL);
            tokio::select! {
                biased;
                () = stop.cancelled() => false,
                () = drain.shutdown() => false,
                () = drain.draining() => true,
                () = wait_wake(wake) => !is_terminal(stop, drain),
                () = tokio::time::sleep(delay) => !is_terminal(stop, drain),
            }
        }
        (BatchLoopSchedule::FixedRateSkip(_), Some(iv)) => {
            tokio::select! {
                biased;
                () = stop.cancelled() => false,
                () = drain.shutdown() => false,
                () = drain.draining() => true,
                () = wait_wake(wake) => !is_terminal(stop, drain),
                _ = iv.tick() => !is_terminal(stop, drain),
            }
        }
        (BatchLoopSchedule::FixedRateSkip(_), None) => unreachable!(),
    }
}

async fn wait_wake(wake: &Option<Arc<Notify>>) {
    match wake {
        Some(notify) => notify.notified().await,
        None => std::future::pending().await,
    }
}
