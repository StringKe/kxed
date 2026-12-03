use super::gate::{ContextGate, ContextLease};
use crate::plugin::health::{PluginActivation, PluginHealth};
use crate::plugin::task_group::TaskGroup;
use crate::plugin::{
    AppState, PluginError, PluginPhase, PluginResult, PluginStopToken, PluginTasks,
};
use crate::request::{HttpPipelineRegistry, HttpStage, PublicHttpGraphs, SealedHttpPipeline};
use std::future::Future;
use std::sync::Arc;

/// `start` 与 `ready` 共用的上下文。`provide` 只在 `start` 可用，`seal_http_pipeline` 只在 `ready` 可用，阶段不对时返回 [`PluginError::WrongPhase`]；hook 返回后上下文失效。
#[derive(Clone)]
pub struct PluginRun {
    plugin: &'static str,
    rank: usize,
    state: AppState,
    health: PluginHealth,
    tasks: TaskGroup,
    gate: ContextGate,
    http: HttpPipelineRegistry,
}

pub(crate) struct RunParts {
    pub(crate) plugin: &'static str,
    pub(crate) rank: usize,
    pub(crate) state: AppState,
    pub(crate) health: PluginHealth,
    pub(crate) tasks: TaskGroup,
    pub(crate) http: HttpPipelineRegistry,
}

impl PluginRun {
    pub(crate) fn new(phase: PluginPhase, parts: RunParts) -> (Self, ContextLease) {
        let (gate, lease) = ContextGate::new(parts.plugin, phase);
        let context = Self {
            plugin: parts.plugin,
            rank: parts.rank,
            state: parts.state,
            health: parts.health,
            tasks: parts.tasks,
            gate,
            http: parts.http,
        };
        (context, lease)
    }

    /// `PluginPhase::Start` 或 `PluginPhase::Ready`。
    pub fn phase(&self) -> PluginPhase {
        self.gate.phase()
    }

    pub fn provide<T>(&self, value: T) -> PluginResult<Arc<T>>
    where
        T: Send + Sync + 'static,
    {
        self.gate.only_in("provide", PluginPhase::Start)?;
        self.gate
            .while_open(|| self.state.insert(self.plugin, value))
    }

    /// 封存全部 HTTP stage registration，供 custom host 生成最终 Router graph。
    /// 每个 composition root 只能在 `ready` 成功调用一次。
    pub fn seal_http_pipeline(&self) -> PluginResult<SealedHttpPipeline> {
        self.gate
            .only_in("seal_http_pipeline", PluginPhase::Ready)?;
        self.gate.while_open(|| self.http.seal())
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
            .config::<T>()
            .map_err(PluginError::from)
    }

    pub fn config_repository(&self) -> PluginResult<Arc<crate::ConfigRepository>> {
        self.state.require::<crate::ConfigRepository>()
    }

    pub fn process_local_probe(&self) -> PluginResult<crate::plugin::ProcessLocalProbe> {
        crate::plugin::ProcessLocalProbe::from_state(&self.state)
    }

    pub fn health(&self) -> PluginHealth {
        self.health.clone()
    }

    /// 全图 Active 的只读信号。能力 plugin 用它把业务准入钉在启动屏障提交之后，而不是各自的 `ready` hook 返回时：后者早于全图提交，启动失败会留下提前执行的副作用。
    pub fn activation(&self) -> PluginActivation {
        self.tasks.activation()
    }

    pub fn stop_token(&self) -> PluginStopToken {
        self.tasks.token()
    }

    pub fn tasks(&self) -> PluginResult<PluginTasks> {
        self.gate.while_open(|| Ok(self.tasks.scope()))
    }

    pub fn spawn<F>(&self, name: impl Into<String>, future: F) -> PluginResult
    where
        F: Future<Output = PluginResult> + Send + 'static,
    {
        self.gate.while_open(|| self.tasks.spawn(name, future))
    }

    pub fn http_transform<F>(&self, stage: HttpStage, transform: F) -> PluginResult
    where
        F: FnOnce(PublicHttpGraphs) -> PublicHttpGraphs + Send + 'static,
    {
        self.gate
            .while_open(|| self.http.register(self.plugin, self.rank, stage, transform))
    }

    /// 注册位于 `Authorization` 之后、`HostDispatch` 之前的全 Host 请求级钩子（如 `TemplatesPlugin` 请求上下文采集）。
    #[doc(hidden)]
    pub fn http_request_hook<F>(&self, transform: F) -> PluginResult
    where
        F: FnOnce(PublicHttpGraphs) -> PublicHttpGraphs + Send + 'static,
    {
        self.gate.while_open(|| {
            self.http
                .register_request_hook(self.plugin, self.rank, transform)
        })
    }
}
