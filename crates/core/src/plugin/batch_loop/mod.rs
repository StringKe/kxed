//! 统一协作批次循环：组合全图激活屏障（[`PluginActivation`]）、停机信号（[`PluginStopToken`]）、
//! 预排空暂停/恢复与活跃批次追踪（[`BackgroundDrain`]），支持固定延时与定频 `Skip` 两种调度策略。

mod driver;
#[cfg(test)]
mod tests;

use super::{BackgroundDrain, PluginActivation, PluginStopToken};
use std::future::Future;
use std::ops::ControlFlow;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::Notify;

/// 批次循环的轮间调度策略。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BatchLoopSchedule {
    /// 上一轮批次完成后等待固定时长再开始下一轮。
    FixedDelay(Duration),
    /// 按固定周期触发；若单轮耗时超出周期则跳过错过节拍（`MissedTickBehavior::Skip`），不补跑堆积。
    FixedRateSkip(Duration),
}

/// 单轮批次完成后的控制信号。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum BatchLoopControl {
    /// 正常结束本轮并按调度策略等待下一轮。
    #[default]
    Continue,
    /// 本轮仍有积压待处理，跳过本轮轮间等待直接进入下一轮（仍受 `stop` 与 `drain` 约束）。
    Immediate,
    /// 主动结束整个批次循环并正常退出 worker。
    Stop,
}

/// 将批次回调返回值转换为 [`BatchLoopControl`]：默认 `()` 表示继续按计划调度。
pub trait IntoBatchLoopControl {
    fn into_batch_loop_control(self) -> BatchLoopControl;
}

impl IntoBatchLoopControl for () {
    fn into_batch_loop_control(self) -> BatchLoopControl {
        BatchLoopControl::Continue
    }
}

impl IntoBatchLoopControl for BatchLoopControl {
    fn into_batch_loop_control(self) -> BatchLoopControl {
        self
    }
}

impl IntoBatchLoopControl for ControlFlow<()> {
    fn into_batch_loop_control(self) -> BatchLoopControl {
        match self {
            ControlFlow::Continue(()) => BatchLoopControl::Continue,
            ControlFlow::Break(()) => BatchLoopControl::Stop,
        }
    }
}

/// 传递给每轮批次回调的协作上下文：供长批次在单条记录之间感知停机或预排空并提前收尾。
#[derive(Clone)]
pub struct BatchLoopCtx {
    pub(super) stop: PluginStopToken,
    pub(super) drain: BackgroundDrain,
}

impl BatchLoopCtx {
    pub fn stop_token(&self) -> &PluginStopToken {
        &self.stop
    }

    pub fn drain(&self) -> &BackgroundDrain {
        &self.drain
    }

    /// 进程是否已收到停机取消或不可逆停机排空信号。
    pub fn is_stopping(&self) -> bool {
        self.stop.is_cancelled() || self.drain.is_shutdown()
    }

    /// 当前是否处于管理端口预排空暂停或停机排空状态。
    pub fn is_draining(&self) -> bool {
        self.drain.is_draining()
    }

    /// 本轮是否应协作让出：收到停机信号或预排空暂停时均为 `true`。
    pub fn should_yield(&self) -> bool {
        self.stop.is_cancelled() || self.drain.is_draining()
    }

    /// 等待直到停机信号取消或进入排空/暂停态。
    pub async fn yielded(&self) {
        tokio::select! {
            biased;
            () = self.stop.cancelled() => {}
            () = self.drain.draining() => {}
        }
    }

    /// 批内受控等待：若期间收到停机或排空信号立即返回 `false`，否则等待满 `duration` 后返回 `!self.should_yield()`。
    pub async fn wait_for(&self, duration: Duration) -> bool {
        if self.should_yield() {
            return false;
        }
        if duration.is_zero() {
            return true;
        }
        tokio::select! {
            biased;
            () = self.yielded() => false,
            () = tokio::time::sleep(duration) => !self.should_yield(),
        }
    }
}

/// 统一协作批次循环的配置选项，供 [`BatchLoop`] 与 [`crate::plugin::PluginRun::spawn_batch_worker`] 共用。
#[derive(Clone, Debug)]
pub struct BatchLoopOptions {
    pub(super) schedule: BatchLoopSchedule,
    pub(super) initial_delay: Duration,
    pub(super) wait_for_activation: bool,
    pub(super) wake: Option<Arc<Notify>>,
}

impl BatchLoopOptions {
    /// 创建固定延时策略的批次循环配置（上一轮完成后等待 `delay`）。
    pub fn fixed_delay(delay: Duration) -> Self {
        Self::new(BatchLoopSchedule::FixedDelay(delay))
    }

    /// 创建定频 `Skip` 策略的批次循环配置（固定周期推进，超时跳过错过节拍）。
    pub fn fixed_rate_skip(period: Duration) -> Self {
        Self::new(BatchLoopSchedule::FixedRateSkip(period))
    }

    pub fn new(schedule: BatchLoopSchedule) -> Self {
        Self {
            schedule,
            initial_delay: Duration::ZERO,
            wait_for_activation: true,
            wake: None,
        }
    }

    /// 设置激活后首轮执行前的启动延迟（等待期间不计 `in_flight`，仍即时响应停机与唤醒）。
    #[must_use]
    pub fn with_initial_delay(mut self, delay: Duration) -> Self {
        self.initial_delay = delay;
        self
    }

    /// 设置是否先等待全图 [`PluginActivation`] 提交 `Active` 再开始首轮（默认 `true`）。
    #[must_use]
    pub fn with_wait_for_activation(mut self, wait: bool) -> Self {
        self.wait_for_activation = wait;
        self
    }

    /// 绑定外部即时唤醒信号：轮间等待或启动延迟期间触发通知可立即进入下一轮（排空暂停期间不生效）。
    #[must_use]
    pub fn with_wake(mut self, wake: Arc<Notify>) -> Self {
        self.wake = Some(wake);
        self
    }

    pub fn schedule(&self) -> BatchLoopSchedule {
        self.schedule
    }

    pub fn initial_delay(&self) -> Duration {
        self.initial_delay
    }

    pub fn should_wait_for_activation(&self) -> bool {
        self.wait_for_activation
    }
}

/// 受管协作批次循环：等待（未激活、启动延迟、暂停、轮间延时）时不计入 `in_flight`；
/// 收到停止后不再进入新批次、当前批次做完即退；排空期间不领新批次。
#[derive(Clone, Debug)]
pub struct BatchLoop {
    options: BatchLoopOptions,
}

impl BatchLoop {
    pub fn new(options: BatchLoopOptions) -> Self {
        Self { options }
    }

    pub fn fixed_delay(delay: Duration) -> Self {
        Self::new(BatchLoopOptions::fixed_delay(delay))
    }

    pub fn fixed_rate_skip(period: Duration) -> Self {
        Self::new(BatchLoopOptions::fixed_rate_skip(period))
    }

    #[must_use]
    pub fn with_initial_delay(mut self, delay: Duration) -> Self {
        self.options = self.options.with_initial_delay(delay);
        self
    }

    #[must_use]
    pub fn with_wait_for_activation(mut self, wait: bool) -> Self {
        self.options = self.options.with_wait_for_activation(wait);
        self
    }

    #[must_use]
    pub fn with_wake(mut self, wake: Arc<Notify>) -> Self {
        self.options = self.options.with_wake(wake);
        self
    }

    /// 驱动协作批次循环直到 `stop` 取消、进入不可逆停机或批次返回 [`BatchLoopControl::Stop`]。
    pub async fn run<F, Fut, Out>(
        self,
        activation: PluginActivation,
        stop: PluginStopToken,
        drain: BackgroundDrain,
        run_batch: F,
    ) where
        F: FnMut(BatchLoopCtx) -> Fut,
        Fut: Future<Output = Out>,
        Out: IntoBatchLoopControl,
    {
        driver::drive(self.options, activation, stop, drain, run_batch).await;
    }
}
