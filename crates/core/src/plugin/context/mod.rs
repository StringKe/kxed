use super::api::PluginResult;
use super::health::{PluginActivation, PluginHealth};
use super::state::AppState;
use super::task_group::TaskGroup;
use super::tasks::PluginStopToken;
use super::PluginTasks;
use super::{PluginError, PluginPhase};
use crate::request::{HttpPipelineRegistry, HttpStage, PublicHttpGraphs, SealedHttpPipeline};
use parking_lot::RwLock;
use std::future::Future;
use std::sync::Arc;
use std::time::{Duration, Instant};

pub struct PluginBuild {
    plugin: &'static str,
    state: AppState,
}

impl PluginBuild {
    pub fn provide<T>(&mut self, value: T) -> PluginResult<Arc<T>>
    where
        T: Send + Sync + 'static,
    {
        self.state.insert(self.plugin, value)
    }

    /// 缺少时返回 `PluginError`，与 handler 侧返回 `Option` 的 `AppCtx::state` 区分。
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

    pub(crate) fn new(plugin: &'static str, state: AppState) -> Self {
        Self { plugin, state }
    }
}

#[derive(Clone)]
struct PluginAccess {
    plugin: &'static str,
    rank: usize,
    state: AppState,
    health: PluginHealth,
    tasks: TaskGroup,
    gate: ContextGate,
    http: HttpPipelineRegistry,
}

#[derive(Clone)]
pub(crate) struct ContextGate {
    plugin: &'static str,
    phase: PluginPhase,
    open: Arc<RwLock<bool>>,
}

pub(crate) struct ContextLease(ContextGate);

impl ContextLease {
    pub(crate) fn close(&self) {
        self.0.close();
    }
}

impl Drop for ContextLease {
    fn drop(&mut self) {
        self.0.close();
    }
}

impl ContextGate {
    fn new(plugin: &'static str, phase: PluginPhase) -> Self {
        Self {
            plugin,
            phase,
            open: Arc::new(RwLock::new(true)),
        }
    }

    pub(crate) fn close(&self) {
        *self.open.write() = false;
    }

    fn while_open<T>(&self, operation: impl FnOnce() -> PluginResult<T>) -> PluginResult<T> {
        let open = self.open.read();
        if !*open {
            return Err(PluginError::InactiveContext {
                plugin: self.plugin,
                phase: self.phase,
            });
        }
        operation()
    }
}

macro_rules! active_accessors {
    () => {
        pub fn require_state<T>(&self) -> PluginResult<Arc<T>>
        where
            T: Send + Sync + 'static,
        {
            self.0.state.require::<T>()
        }

        pub fn app_state(&self) -> AppState {
            self.0.state.clone()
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
            self.0.state.require::<crate::ConfigRepository>()
        }

        pub fn health(&self) -> PluginHealth {
            self.0.health.clone()
        }

        /// 全图 Active 的只读信号。能力 plugin 用它把业务准入钉在启动屏障提交之后，
        /// 而不是各自的 `ready` hook 返回时：后者早于全图提交，启动失败会留下提前执行的副作用。
        pub fn activation(&self) -> PluginActivation {
            self.0.tasks.activation()
        }

        pub fn stop_token(&self) -> PluginStopToken {
            self.0.tasks.token()
        }

        pub fn tasks(&self) -> PluginResult<PluginTasks> {
            self.0.gate.while_open(|| Ok(self.0.tasks.scope()))
        }

        pub fn spawn<F>(&self, name: impl Into<String>, future: F) -> PluginResult
        where
            F: Future<Output = PluginResult> + Send + 'static,
        {
            self.0.gate.while_open(|| self.0.tasks.spawn(name, future))
        }

        pub fn http_transform<F>(&self, stage: HttpStage, transform: F) -> PluginResult
        where
            F: FnOnce(PublicHttpGraphs) -> PublicHttpGraphs + Send + 'static,
        {
            self.0.gate.while_open(|| {
                self.0
                    .http
                    .register(self.0.plugin, self.0.rank, stage, transform)
            })
        }
    };
}

#[derive(Clone)]
pub struct PluginStart(PluginAccess);

impl PluginStart {
    pub fn provide<T>(&self, value: T) -> PluginResult<Arc<T>>
    where
        T: Send + Sync + 'static,
    {
        self.0
            .gate
            .while_open(|| self.0.state.insert(self.0.plugin, value))
    }

    active_accessors!();

    pub(crate) fn new(
        plugin: &'static str,
        rank: usize,
        state: AppState,
        health: PluginHealth,
        tasks: TaskGroup,
        http: HttpPipelineRegistry,
    ) -> (Self, ContextLease) {
        let gate = ContextGate::new(plugin, PluginPhase::Start);
        let context = Self(PluginAccess {
            plugin,
            rank,
            state,
            health,
            tasks,
            gate: gate.clone(),
            http,
        });
        (context, ContextLease(gate))
    }
}

#[derive(Clone)]
pub struct PluginReady(PluginAccess);

impl PluginReady {
    active_accessors!();

    pub(crate) fn new(
        plugin: &'static str,
        rank: usize,
        state: AppState,
        health: PluginHealth,
        tasks: TaskGroup,
        http: HttpPipelineRegistry,
    ) -> (Self, ContextLease) {
        let gate = ContextGate::new(plugin, PluginPhase::Ready);
        let context = Self(PluginAccess {
            plugin,
            rank,
            state,
            health,
            tasks,
            gate: gate.clone(),
            http,
        });
        (context, ContextLease(gate))
    }

    /// 封存全部 HTTP stage registration，供 custom host 生成最终 Router graph。
    /// 每个 composition root 只能成功调用一次。
    pub fn seal_http_pipeline(&self) -> PluginResult<SealedHttpPipeline> {
        self.0.gate.while_open(|| self.0.http.seal())
    }
}

macro_rules! stop_context {
    ($name:ident) => {
        #[derive(Clone)]
        pub struct $name {
            state: AppState,
            stop: PluginStopToken,
            deadline: Instant,
            total: Duration,
        }

        impl $name {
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

            pub(crate) fn new(
                state: AppState,
                stop: PluginStopToken,
                deadline: Instant,
                total: Duration,
            ) -> Self {
                Self {
                    state,
                    stop,
                    deadline,
                    total,
                }
            }
        }
    };
}

stop_context!(PluginDrain);
stop_context!(PluginShutdown);

/// fraction 来自下游常量，NaN 与越界值不能让 `Duration::mul_f32` panic 或放大预算。
pub(super) fn budget_slice(
    total: Duration,
    remaining: Duration,
    fraction: f32,
    floor: Duration,
) -> Duration {
    let fraction = if fraction.is_nan() {
        0.0
    } else {
        fraction.clamp(0.0, 1.0)
    };
    // fraction 已限定在 0..=1，浮点舍入仍可能越过 Duration::MAX；整数 total 是安全上界。
    let scaled =
        Duration::try_from_secs_f64(f64::from(fraction) * total.as_secs_f64()).unwrap_or(total);
    remaining.min(scaled.max(floor))
}

#[cfg(test)]
mod tests;
