use super::budget_slice;
use crate::plugin::{AppState, PluginError, PluginPhase, PluginResult, PluginStopToken};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// `begin_drain`、`drain`、`shutdown` 共用的上下文。
#[derive(Clone)]
pub struct PluginStop {
    state: AppState,
    stop: PluginStopToken,
    deadline: Instant,
    total: Duration,
    phase: PluginPhase,
    abandoned: Arc<[PluginPhase]>,
}

impl PluginStop {
    pub(crate) fn new(
        state: AppState,
        stop: PluginStopToken,
        deadline: Instant,
        total: Duration,
        phase: PluginPhase,
        abandoned: Arc<[PluginPhase]>,
    ) -> Self {
        Self {
            state,
            stop,
            deadline,
            total,
            phase,
            abandoned,
        }
    }

    /// `PluginPhase::BeginDrain`、`Drain` 或 `Shutdown`。
    pub fn phase(&self) -> PluginPhase {
        self.phase
    }

    /// 本 plugin 此前超时并在宽限后被丢弃的停止阶段。`shutdown` 总会运行，据此补做被打断的收尾。
    pub fn abandoned(&self) -> &[PluginPhase] {
        &self.abandoned
    }

    pub fn require_state<T>(&self) -> PluginResult<Arc<T>>
    where
        T: Send + Sync + 'static,
    {
        self.state.require::<T>()
    }

    pub fn app_state(&self) -> AppState {
        self.state.clone()
    }

    pub fn config<T>(&self) -> PluginResult<Arc<T>>
    where
        T: crate::ConfigSection,
    {
        self.config_repository()?
            .section::<T>()
            .map_err(|error| PluginError::message(error.to_string()))
    }

    pub fn config_repository(&self) -> PluginResult<Arc<crate::ConfigRepository>> {
        self.state.require::<crate::ConfigRepository>()
    }

    /// hook 超过期限时先取消这个 token，再给一段宽限；hook 在宽限内观察到取消并返回就不会被丢弃。
    pub fn stop_token(&self) -> PluginStopToken {
        self.stop.clone()
    }

    pub fn deadline(&self) -> Instant {
        self.deadline
    }

    pub fn remaining(&self) -> Duration {
        self.deadline.saturating_duration_since(Instant::now())
    }

    /// 整个进程的 drain/shutdown 总预算，来自 `shutdown_timeout`。
    /// 下游用它按比例派生自己的子预算，而不是写死常量。
    pub fn total_budget(&self) -> Duration {
        self.total
    }

    /// 按比例切一份剩余预算，至少 `floor`，不超过 `remaining()`。
    /// 用于「主体收尾 + 一小段兜底 grace」这类两段式 drain。
    pub fn slice(&self, fraction: f32, floor: Duration) -> Duration {
        budget_slice(self.total, self.remaining(), fraction, floor)
    }
}
