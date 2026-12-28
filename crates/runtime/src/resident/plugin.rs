//! `ResidentPlugin`：应用装配阶段挂载 Resident 能力的插件入口。进程内无任何 `#[resident]` 声明时保持空转，不注册运行期状态也不启动后台任务。

use crate::fabric::FabricHandle;
use crate::resident::placement::{handover, watch};
use crate::resident::registration::{ResidentRegistration, validate_residents};
use crate::resident::{ResidentService, ResidentSettings};
use kxed_core::ProcessCapabilities;
use kxed_core::plugin::{
    CleanupBarrier, Plugin, PluginBuild, PluginCapability, PluginDeclaration, PluginError,
    PluginResult, PluginRun, PluginStop,
};
use std::sync::Arc;
use std::time::Duration;

/// 停用屏障在 `deactivate_timeout` 之上预留的调度余量比例与下界，吸收收到关停信号到开始执行 `deactivate` 之间的运行时调度延迟，上限受 `ctx.remaining()` 约束。
const DRAIN_GRACE_FRACTION: f32 = 0.1;
const DRAIN_GRACE_FLOOR: Duration = Duration::from_millis(250);

/// 强制取消 actor 任务后预留给 `join_actors` 的窗口比例与下界，使业务状态在进程退出前完成析构。
const ABORT_JOIN_FRACTION: f32 = 0.1;
const ABORT_JOIN_FLOOR: Duration = Duration::from_millis(250);

/// Resident 能力的插件依赖标记，供下游插件通过 `dependencies.require_capability::<ResidentCapability>()` 声明启动与停机顺序依赖。
#[derive(Clone, Copy, Debug, Default)]
pub struct ResidentCapability;

impl PluginCapability for ResidentCapability {}

/// 挂载并管理进程内 [`ResidentService`]、放置视图监听与优雅停机交接的插件。
pub struct ResidentPlugin {
    settings: ResidentSettings,
    service: Option<Arc<ResidentService>>,
    fabric: Option<FabricHandle>,
}

impl ResidentPlugin {
    pub fn new(settings: ResidentSettings) -> Self {
        Self {
            settings,
            service: None,
            fabric: None,
        }
    }

    fn close(&mut self) {
        if let Some(service) = self.service.take() {
            service.shutdown();
        }
    }

    fn has_declarations() -> bool {
        inventory::iter::<ResidentRegistration>
            .into_iter()
            .next()
            .is_some()
    }
}

impl Default for ResidentPlugin {
    fn default() -> Self {
        Self::new(ResidentSettings::default())
    }
}

impl Plugin for ResidentPlugin {
    /// 声明提供 `ResidentCapability` 并绑定 `CleanupBarrier::Shutdown`：manager 不给 `shutdown` 套外层超时，
    /// 由它自行限时回收全部 actor 任务，每轮等待取 `ctx.remaining()`，不低于 `ABORT_JOIN_FLOOR`。
    fn declare(&self, dependencies: &mut PluginDeclaration) {
        dependencies
            .provide_capability::<ResidentCapability>()
            .completion_barrier(CleanupBarrier::Shutdown);
    }

    fn build(&mut self, _ctx: &mut PluginBuild) -> PluginResult {
        self.settings
            .validate()
            .map_err(|error| PluginError::message(error.to_string()))?;
        validate_residents().map_err(|error| PluginError::message(error.to_string()))
    }

    async fn start(&mut self, ctx: PluginRun) -> PluginResult {
        if !Self::has_declarations() {
            return Ok(());
        }
        let fabric = ctx.require_state::<FabricHandle>()?;
        check_hosting(&self.settings, fabric.capabilities())?;
        // 向集群广播本进程的托管意愿，使启用托管的节点进入放置候选集。
        fabric.set_resident_hosting(self.settings.hosting_enabled);
        let service = ctx.provide(
            ResidentService::with_fabric(
                self.settings.clone(),
                ctx.app_state(),
                fabric.as_ref().clone(),
            )
            .with_activation(ctx.activation()),
        )?;
        self.service = Some(service.clone());
        self.fabric = Some(fabric.as_ref().clone());
        let watch_fabric = fabric.as_ref().clone();
        let placement = service.placement();
        let table = service.table();
        let watch_settings = self.settings.clone();
        let stop = ctx.stop_token();
        ctx.spawn("resident-placement-watch", async move {
            watch::run(watch_fabric, placement, table, watch_settings, stop).await;
            Ok(())
        })
    }

    async fn ready(&mut self, _ctx: PluginRun) -> PluginResult {
        let (Some(service), Some(fabric)) = (&self.service, &self.fabric) else {
            return Ok(());
        };
        // 集群模式下未显式固定 `fabric.node_id` 时，重启生成新 `NodeId` 会导致额外的归属重排；记入日志与指标供运维观测。
        let unstable = fabric.is_in_cluster() && !fabric.has_explicit_identity();
        if unstable {
            tracing::info!(
                "resident placement: this process runs in a cluster without an explicit \
                 fabric.node_id / fabric.generation pair; a process restart reshuffles entity \
                 ownership more than necessary because fresh_id() picks a new NodeId on every boot"
            );
        }
        service
            .placement()
            .metrics()
            .set_unstable_identity(unstable);
        Ok(())
    }

    /// 停止接纳新的冷激活与接管握手，保持 `resident_hosting` 与已激活实体继续服务直至进入 `drain`。
    async fn begin_drain(&mut self, _ctx: PluginStop) -> PluginResult {
        if let Some(service) = &self.service {
            service.begin_drain();
        }
        Ok(())
    }

    /// 撤销托管候选资格并等待本地实体完成 `deactivate`；客户端传输层在此之前已先行排空关闭。
    async fn drain(&mut self, ctx: PluginStop) -> PluginResult {
        if let Some(fabric) = &self.fabric {
            fabric.set_resident_hosting(false);
        }
        let Some(service) = &self.service else {
            return Ok(());
        };
        let unfinished_before = service.metrics().deactivate_unfinished();
        service.drain();
        // 从共享停机窗口中预留强制取消后的 `join_actors` 时间，其余预算用于等待进行中的 `handle` 与 `deactivate` 自然收尾。
        let reserve = ctx.slice(ABORT_JOIN_FRACTION, ABORT_JOIN_FLOOR);
        let budget = self
            .settings
            .call_timeout
            .saturating_add(self.settings.deactivate_timeout)
            .saturating_add(ctx.slice(DRAIN_GRACE_FRACTION, DRAIN_GRACE_FLOOR))
            .min(ctx.remaining().saturating_sub(reserve));
        if !service.wait_drained(budget).await {
            let remaining = service.active();
            service.abort_actors();
            let joined = service.join_actors(reserve.min(ctx.remaining())).await;
            tracing::warn!(
                remaining,
                joined,
                "resident drain budget exhausted; actors were aborted"
            );
            return Err(PluginError::message(format!(
                "resident drain budget exhausted with {remaining} active entities \
                 (aborted, joined={joined})"
            )));
        }
        if let Some(fabric) = self
            .fabric
            .as_ref()
            .filter(|_| service.placement().was_hosted())
        {
            // 为下游插件预留收尾余量后等待接任节点采纳新视图并完成释放握手。
            let tail = ctx.slice(DRAIN_GRACE_FRACTION, DRAIN_GRACE_FLOOR);
            let budget = ctx.remaining().saturating_sub(reserve).saturating_sub(tail);
            if !handover::await_successors(fabric, &self.settings, budget).await {
                tracing::warn!(
                    "resident drain: the handover wait ended before every successor adopted a view without this process and finished its release handshake; successors fall back to lease_wait"
                );
            }
        }
        let unfinished = service.metrics().deactivate_unfinished() - unfinished_before;
        if unfinished != 0 {
            return Err(PluginError::message(format!(
                "resident drain finished with {unfinished} deactivate calls cancelled at \
                 deactivate_timeout or panicked; entity state may not have been persisted"
            )));
        }
        Ok(())
    }

    /// 先广播取消全体 actor 任务再有界等待析构完毕，覆盖并发插入窄窗口内新启动的任务。
    async fn shutdown(&mut self, ctx: PluginStop) -> PluginResult {
        let service = self.service.clone();
        if let Some(service) = &service {
            service.drain();
            service.abort_actors();
        }
        let joined = match &service {
            Some(service) => {
                let mut joined = service
                    .join_actors(ctx.remaining().max(ABORT_JOIN_FLOOR))
                    .await;
                if joined && service.active() != 0 {
                    service.abort_actors();
                    joined = service
                        .join_actors(ctx.remaining().max(ABORT_JOIN_FLOOR))
                        .await;
                }
                joined
            }
            None => true,
        };
        self.close();
        if !joined {
            return Err(PluginError::message(
                "resident shutdown budget exhausted before every actor task was joined",
            ));
        }
        Ok(())
    }
}

impl Drop for ResidentPlugin {
    fn drop(&mut self) {
        self.close();
    }
}

/// 校验启用 `residents.hosting.enabled` 的进程同时具备 `TASK_EXECUTION` 能力。
#[doc(hidden)]
pub fn check_hosting(
    settings: &ResidentSettings,
    capabilities: ProcessCapabilities,
) -> PluginResult {
    if !ResidentPlugin::has_declarations()
        || !settings.hosting_enabled
        || capabilities.contains(ProcessCapabilities::TASK_EXECUTION)
    {
        return Ok(());
    }
    Err(PluginError::config(
        "residents.hosting.enabled requires tasks.execution.enabled: a process without the \
         TASK_EXECUTION capability can never be a resident placement candidate; enable \
         tasks.execution or set residents.hosting.enabled=false",
    ))
}

/// 返回给定配置下的单轮接管跨度，供配置预检校验 `call_timeout` 边界。
#[doc(hidden)]
pub fn claim_span(settings: &ResidentSettings) -> Duration {
    crate::resident::placement::claim::claim_span(settings)
}
