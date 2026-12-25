use super::gate::{ContextGate, ContextLease};
use crate::plugin::health::{PluginActivation, PluginHealth};
use crate::plugin::task_group::TaskGroup;
use crate::plugin::{
    AppState, BatchLoop, BatchLoopCtx, BatchLoopOptions, IntoBatchLoopControl, PluginError,
    PluginPhase, PluginResult, PluginStopToken, PluginTasks,
};
use crate::request::{HttpPipelineRegistry, HttpStage, PublicHttpGraphs, SealedHttpPipeline};
use crate::{ExtraHttpListeners, HttpListenerService};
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

    /// 在 `start` 或 `ready` 阶段向 [`crate::debug_trace::TraceRegistry`] 补充注册 trace 面板与聚合器。
    pub fn register_trace_contributor(
        &self,
        contributor: Arc<dyn crate::debug_trace::TraceContributor>,
    ) -> PluginResult {
        crate::debug_trace::TraceRegistry::for_state(&self.state)?.register(contributor);
        Ok(())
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

    /// 进程级后台任务排空协调句柄：统一对接 `/drain/tasks` 暂停/恢复与停机，供 `spawn_worker` 循环协作暂停与跟踪活跃批次。
    pub fn background_drain(&self) -> crate::plugin::BackgroundDrain {
        self.state
            .get::<crate::plugin::BackgroundDrain>()
            .map(|drain| (*drain).clone())
            .unwrap_or_default()
    }

    /// 返回当前生效的后台暂停/排空令牌（`POST /drain/tasks` 或停机时取消，`DELETE /drain/tasks` 恢复后替换）。
    pub fn worker_drain_token(&self) -> tokio_util::sync::CancellationToken {
        self.background_drain().token()
    }

    /// 原子检查非排空态并获取活跃后台批次 RAII 守卫；持有期间计入 `GET /drain/tasks` 的 `in_flight`。
    #[must_use]
    pub fn try_enter_background_batch(&self) -> Option<crate::plugin::BackgroundBatchGuard> {
        self.background_drain().try_enter_batch()
    }

    /// 无条件获取活跃后台批次 RAII 守卫；持有期间计入 `GET /drain/tasks` 的 `in_flight`。
    pub fn enter_background_batch(&self) -> crate::plugin::BackgroundBatchGuard {
        self.background_drain().enter_batch()
    }

    pub fn tasks(&self) -> PluginResult<PluginTasks> {
        self.gate.while_open(|| Ok(self.tasks.scope()))
    }

    /// 当前进程运行角色（`server.role`）；测试 harness 未注入时默认为 `ProcessRole::All`。
    pub fn process_role(&self) -> crate::ProcessRole {
        self.state
            .get::<crate::ProcessRole>()
            .map(|role| *role)
            .unwrap_or(crate::ProcessRole::All)
    }

    /// 当前进程是否允许运行后台工作（Task/Cron/Outbox/定时器）；
    /// `server.role = "web"` 或同时关闭 `tasks.execution.enabled` 与 `tasks.scheduling.enabled` 时返回 `false`。
    pub fn has_background_workers(&self) -> bool {
        if self.process_role() == crate::ProcessRole::Web {
            return false;
        }
        self.state
            .get::<crate::ProcessCapabilities>()
            .map(|caps| caps.has_background_workers())
            .unwrap_or(true)
    }

    pub fn spawn<F>(&self, name: impl Into<String>, future: F) -> PluginResult
    where
        F: Future<Output = PluginResult> + Send + 'static,
    {
        self.gate.while_open(|| self.tasks.spawn(name, future))
    }

    /// 启动仅在 worker/all 角色下运行的后台任务（如 Outbox 中继、定时器、巡检）；
    /// 当 `has_background_workers()` 为 `false`（如 `server.role = "web"`）时静默跳过，不产生并发双写。
    pub fn spawn_worker<F>(&self, name: impl Into<String>, future: F) -> PluginResult
    where
        F: Future<Output = PluginResult> + Send + 'static,
    {
        let name = name.into();
        if !self.has_background_workers() {
            tracing::info!(
                target: "kxed::runtime",
                task = %name,
                role = %self.process_role(),
                "skipping background worker task in web-only role"
            );
            return Ok(());
        }
        self.spawn(name, future)
    }

    /// 启动受管协作批次循环 worker：基于 [`Self::spawn_worker`]（在 `web` 角色或关闭后台工作时自动跳过），
    /// 统一组合全图 `activation` 等待、`PluginStopToken` 停机、`BackgroundDrain` 预排空暂停/恢复与 `in_flight` 追踪，
    /// 以及固定延时或定频 `Skip` 调度；等待期间不计 `in_flight`，停机后不领新批次。
    pub fn spawn_batch_worker<F, Fut, Out>(
        &self,
        name: impl Into<String>,
        options: BatchLoopOptions,
        run_batch: F,
    ) -> PluginResult
    where
        F: FnMut(BatchLoopCtx) -> Fut + Send + 'static,
        Fut: Future<Output = Out> + Send + 'static,
        Out: IntoBatchLoopControl + Send + 'static,
    {
        let activation = self.activation();
        let stop = self.stop_token();
        let stop_after = stop.clone();
        let drain = self.background_drain();
        self.spawn_worker(name, async move {
            BatchLoop::new(options)
                .run(activation, stop, drain, run_batch)
                .await;
            // service task 在插件 drain 取消 stop_token 前返回 Ok(()) 会被 TaskGroup 判为提前退出。
            stop_after.cancelled().await;
            Ok(())
        })
    }

    /// 在 `start` 阶段登记一条独立 HTTP 监听（不挂主路由，也不出现在运维/探针端口），由宿主 `TransportPlugin` 统一绑定与优雅关闭。
    pub fn register_http_listener(
        &self,
        name: impl Into<String>,
        service: HttpListenerService,
    ) -> PluginResult {
        self.gate
            .only_in("register_http_listener", PluginPhase::Start)?;
        self.gate.while_open(|| {
            self.state
                .require::<ExtraHttpListeners>()?
                .register(name, service)
        })
    }

    pub fn http_transform<F>(&self, stage: HttpStage, transform: F) -> PluginResult
    where
        F: FnOnce(PublicHttpGraphs) -> PublicHttpGraphs + Send + 'static,
    {
        self.gate
            .while_open(|| self.http.register(self.plugin, self.rank, stage, transform))
    }

    /// 把 `router` 合并为主路由的最内层：应用路由与其他插件路由优先，未命中的请求才交给它；
    /// 按 Host 分发后台的 Livecell 包在外层。`router` 可带 fallback，主路由已有 fallback 时启动失败并指名插件。
    pub fn http_fallback_route(&self, router: crate::http::Router) -> PluginResult {
        self.gate.while_open(|| {
            self.http
                .register_fallback_route(self.plugin, self.rank, move |graphs| {
                    graphs.merge_main(router)
                })
        })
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

    /// 注册位于 `HttpStage::ErrorPages` 内侧、`HttpStage::Security` 外侧的宿主安全守卫，不占插件级 `Security` 单例槽位。
    #[doc(hidden)]
    pub fn http_host_outer_security<F>(&self, transform: F) -> PluginResult
    where
        F: FnOnce(PublicHttpGraphs) -> PublicHttpGraphs + Send + 'static,
    {
        self.gate.while_open(|| {
            self.http
                .register_host_outer_security(self.plugin, self.rank, transform)
        })
    }
}
