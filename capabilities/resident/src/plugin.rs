//! `ResidentPlugin`：composition root 里挂载 Resident 能力的入口。没有任何
//! `#[resident]` 声明时立即空转，不 provide service、不 spawn task——这条决
//! 定 `default-process-smoke` 的固定端口占用假设不受影响。

use crate::declaration::{validate_residents, ResidentDecl};
use crate::placement::{handover, watch};
use crate::service::{clear_active, install_active};
use crate::{ResidentService, ResidentSettings};
use kxed_core::plugin::{
    CleanupBarrier, Plugin, PluginBuild, PluginCapability, PluginDependencies, PluginDrain,
    PluginError, PluginFuture, PluginReady, PluginResult, PluginShutdown, PluginStart,
};
use kxed_fabric::FabricHandle;
use std::sync::Arc;
use std::time::Duration;

/// 停用屏障在 `deactivate_timeout` 之上多给的调度余量：actor 收到 shutdown 到真正开始跑 `deactivate` 之间还要过一次 runtime 调度，卡得太紧会让本来能跑完的收尾被误判成超时。
/// 余量按进程 drain 总预算切一成、下界 250ms：预算宽的部署给得起更长的调度抖动窗口，预算紧的部署也不会被这一段挤掉真正的收尾时间。上界仍由 `ctx.remaining()` 的全局 deadline 兜住。
const DRAIN_GRACE_FRACTION: f32 = 0.1;
const DRAIN_GRACE_FLOOR: Duration = Duration::from_millis(250);

/// 强制取消之后 join 的预算，从同一个窗口里预留而不是额外追加：abort 只是请求
/// 取消，future 要再被调度一次才会析构，没有这一段就只能报告「已 abort」而无法
/// 证明业务状态真的被 drop 过。
const ABORT_JOIN_FRACTION: f32 = 0.1;
const ABORT_JOIN_FLOOR: Duration = Duration::from_millis(250);

/// 其他 Plugin 用 `dependencies.require_capability::<ResidentCapability>()`
/// 表达「需要 Resident 能力已经就绪」，不需要知道具体是哪个 Plugin 提供它。
#[derive(Clone, Copy, Debug, Default)]
pub struct ResidentCapability;

impl PluginCapability for ResidentCapability {}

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
            clear_active(&service);
        }
    }

    fn has_declarations() -> bool {
        inventory::iter::<ResidentDecl>.into_iter().next().is_some()
    }
}

impl Default for ResidentPlugin {
    fn default() -> Self {
        Self::new(ResidentSettings::default())
    }
}

impl Plugin for ResidentPlugin {
    fn dependencies(&self, dependencies: &mut PluginDependencies) {
        dependencies.provide_capability::<ResidentCapability>();
    }

    /// `shutdown` 要 abort 并 join 每实体一条的 actor task。外层超时丢掉这个
    /// future 只会让 join 中途消失，业务状态重新变成「被进程退出丢弃」；hook
    /// 自己按 `ctx.remaining()` 与 `ABORT_JOIN_FLOOR` 保持有界。
    fn cleanup_barrier(&self) -> CleanupBarrier {
        CleanupBarrier::Shutdown
    }

    fn build(&mut self, _ctx: &mut PluginBuild) -> PluginResult {
        self.settings
            .validate()
            .map_err(|error| PluginError::message(error.to_string()))?;
        validate_residents().map_err(|error| PluginError::message(error.to_string()))
    }

    fn start<'a>(&'a mut self, ctx: PluginStart) -> PluginFuture<'a> {
        Box::pin(async move {
            if !Self::has_declarations() {
                return Ok(());
            }
            let fabric = ctx.require_state::<FabricHandle>()?;
            hosting_requires_task_execution(&fabric, self.settings.hosting_enabled)?;
            // 不发布这个 kv，本机就不在自己的候选集里，degraded 恒真、租约永不
            // 刷新，连 N=1 的调用都会拿到 Unavailable。
            fabric.set_resident_hosting(self.settings.hosting_enabled);
            let service = ctx.provide(ResidentService::with_fabric(
                self.settings.clone(),
                ctx.app_state(),
                fabric.as_ref().clone(),
            ))?;
            self.service = Some(service.clone());
            self.fabric = Some(fabric.as_ref().clone());
            install_active(&service).map_err(PluginError::message)?;
            let watch_fabric = fabric.as_ref().clone();
            let placement = service.placement();
            let table = service.table();
            let watch_settings = self.settings.clone();
            let stop = ctx.stop_token();
            ctx.spawn("resident-placement-watch", async move {
                watch::run(watch_fabric, placement, table, watch_settings, stop).await;
                Ok(())
            })
        })
    }

    fn ready<'a>(&'a mut self, _ctx: PluginReady) -> PluginFuture<'a> {
        Box::pin(async move {
            let (Some(service), Some(fabric)) = (&self.service, &self.fabric) else {
                return Ok(());
            };
            // 只有「按集群运行」且「NodeId 每次重启都重新生成」两条同时成立，重启才会
            // 无谓地重排实体归属。它只增加重排开销、不影响正确性，所以日志只到 info，
            // 告警看 unstable identity 指标；显式配置了 fabric.node_id 的部署不报。
            let unstable = fabric.in_cluster() && !fabric.has_explicit_identity();
            // 这里不再同步补算放置视图：`is_accepting()` 在本 Plugin 自己的
            // `ready()` 阶段仍未翻真，补算等价于白跑一次 tick。真正兜底见
            // `crate::reference::resolve_route` 与 `watch.rs` 的 degraded 重算。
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
        })
    }

    /// 停止接纳新的冷激活与新的接管握手，但不动已激活实体：它们要继续服务到
    /// `drain` 真正开始停用为止。hosting 留到 `drain` 才撤：撤掉即退出候选集，已激活实体的调用随视图变化被拒。
    fn begin_drain<'a>(&'a mut self, _ctx: PluginDrain) -> PluginFuture<'a> {
        Box::pin(async move {
            if let Some(service) = &self.service {
                service.begin_drain();
            }
            Ok(())
        })
    }

    /// Transport 在依赖图上排在 Resident 之后 start，因此先 drain：`deactivate`
    /// 运行时客户端连接已经全部关闭，业务不得在其中依赖向自己的客户端推送，
    /// 告别帧必须由业务在 Transport drain 之前自己发（见 `docs/RESIDENT.md`）。
    fn drain<'a>(&'a mut self, ctx: PluginDrain) -> PluginFuture<'a> {
        Box::pin(async move {
            if let Some(fabric) = &self.fabric {
                fabric.set_resident_hosting(false);
            }
            let Some(service) = &self.service else {
                return Ok(());
            };
            let unfinished_before = service.metrics().deactivate_unfinished();
            service.drain();
            // 屏障必须在这里等：actor 是每实体一条的裸 task，不在 managed task
            // 组里，drain 立刻返回等于把全部 `deactivate` 交给进程退出去丢弃。
            // 自愿收尾的等待又不能吃光整个窗口：`drain` 与 `shutdown` 共用一个 deadline，等满之后 `remaining()` 归零，abort 就没有 join 的余地，强制取消退化成「发了信号但没人证明 future 真的析构过」。
            let reserve = ctx.slice(ABORT_JOIN_FRACTION, ABORT_JOIN_FLOOR);
            // 执行中的 handle 不与 shutdown 竞争，最长跑满 call_timeout 才轮到 deactivate。
            let budget = self
                .settings
                .call_timeout
                .saturating_add(self.settings.deactivate_timeout)
                .saturating_add(ctx.slice(DRAIN_GRACE_FRACTION, DRAIN_GRACE_FLOOR))
                .min(ctx.remaining().saturating_sub(reserve));
            if !service.wait_drained(budget).await {
                let remaining = service.active();
                // 自愿收尾的预算用完了，剩下的只能强制取消：留着它们等进程退出
                // 等于把业务状态的析构交给 `exit()`，`Drop` 一次都不会跑。
                service.abort_actors();
                // join 只用预留窗口：同步阻塞的 actor 等不完时交给 shutdown 再 abort 并 join，排在后面的 plugin 保有剩余预算。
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
                // 交接之后 Event、Presence 等还要收尾，留出一份 drain 宽限给它们。
                let tail = ctx.slice(DRAIN_GRACE_FRACTION, DRAIN_GRACE_FLOOR);
                let budget = ctx.remaining().saturating_sub(reserve).saturating_sub(tail);
                if !handover::await_successors(fabric, &self.settings, budget).await {
                    tracing::warn!("resident drain: the handover wait ended before every successor adopted a view without this process and finished its release handshake; successors fall back to lease_wait");
                }
            }
            // 指标与日志在进程退出前多半来不及被抓取，退出码是发布流程唯一可靠的信号。
            let unfinished = service.metrics().deactivate_unfinished() - unfinished_before;
            if unfinished != 0 {
                return Err(PluginError::message(format!(
                    "resident drain finished with {unfinished} deactivate calls cancelled at \
                     deactivate_timeout or panicked; entity state may not have been persisted"
                )));
            }
            Ok(())
        })
    }

    /// abort 排在任何 await 之前：先让全部 actor future 处于「下一次 poll 即析构」
    /// 的状态，再有界 join。反过来做的话，join 会先等满预算才轮到 abort。
    fn shutdown<'a>(&'a mut self, ctx: PluginShutdown) -> PluginFuture<'a> {
        Box::pin(async move {
            let service = self.service.clone();
            if let Some(service) = &service {
                service.drain();
                service.abort_actors();
            }
            // 下界不是「无视 deadline」：`CleanupBarrier::Shutdown` 下没有外层超时
            // 会丢弃这个 future，join 必须自己有界；abort 之后仍需要一次调度才能
            // 让 future 走到析构，remaining 已经归零时给 0 等于白 abort。
            let joined = match &service {
                Some(service) => {
                    let mut joined = service
                        .join_actors(ctx.remaining().max(ABORT_JOIN_FLOOR))
                        .await;
                    // `close()` 不阻止后续 spawn：slot 已插入但 actor 还没进 tracker 的窄
                    // 窗口里 join 会先看到空集合返回，active 不为零就说明还有漏网的 spawn。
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
        })
    }
}

impl Drop for ResidentPlugin {
    fn drop(&mut self) {
        self.close();
    }
}

/// `resident_hosts()` 要求候选节点同时具备 `TASK_EXECUTION`，所以关掉 Task
/// 执行面却仍宣称 `resident_hosting=true` 的进程永远进不了自己的候选集：本机
/// 调用恒 `Unavailable`，对端还会因为这条 kv 误以为它是候选。启动期拒绝。
fn hosting_requires_task_execution(fabric: &FabricHandle, hosting_enabled: bool) -> PluginResult {
    if !hosting_enabled
        || fabric
            .capabilities()
            .contains(kxed_fabric::NodeCapabilities::TASK_EXECUTION)
    {
        return Ok(());
    }
    Err(PluginError::message(
        "residents.hosting.enabled requires tasks.execution.enabled: a process without the \
         TASK_EXECUTION capability can never be a resident placement candidate; enable \
         tasks.execution or set residents.hosting.enabled=false",
    ))
}
