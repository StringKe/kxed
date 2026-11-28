//! `ResidentService`：进程内的 Resident 运行期，承载路由判定、本地投递、冷激活与指标导出。

use crate::fabric::FabricHandle;
#[cfg(test)]
use crate::fabric::NodeId;
use crate::resident::fence::FenceSource;
use crate::resident::metrics::{ResidentMetrics, ResidentMetricsSnapshot};
use crate::resident::placement::{PlacementMetricsSnapshot, PlacementState, PlacementWatch};
use crate::resident::settings::{ResidentSettings, ResidentSettingsError};
use crate::resident::table::{ResidentHandle, ResidentKey, ResidentTable};
use crate::resident::{Resident, ResidentId, ResidentRef};
use kxed_core::plugin::{AppState, PluginActivation};
use std::sync::atomic::AtomicBool;
use std::sync::Arc;
use tokio::sync::{watch, Semaphore};

mod drain;
pub(crate) mod inbound;
mod route;

pub(crate) use route::{RouteError, RouteTarget};

/// 本进程的 Resident 运行期句柄，由 [`crate::resident::ResidentPlugin`] 注册至 `AppState` 并经 [`crate::resident::AppCtxResidents`] 访问。
pub struct ResidentService {
    settings: ResidentSettings,
    table: Arc<ResidentTable>,
    state: AppState,
    fence: Arc<FenceSource>,
    metrics: Arc<ResidentMetrics>,
    placement: Arc<PlacementState>,
    fabric: Option<FabricHandle>,
    activation: Option<PluginActivation>,
    /// 用 `watch` 向后台接管握手与通知转发任务广播可异步等待的关闭信号。
    closed: watch::Sender<bool>,
    /// `begin_drain` 置假后拒绝新的冷激活与接管握手，已激活实体继续服务至 `drain` 开始。
    admitting: AtomicBool,
    /// 入站 `notify` 派生后台任务的并发许可，上限取 `residents.capacity.instances`。
    notify_tasks: Arc<Semaphore>,
    /// 当前进程是否为运维命令进程，在构造时一次性判定。
    command_process: bool,
}

impl ResidentService {
    /// 构造不接入集群放置的独立运行期，所有路由固定在本地执行，并在构造时校验 `settings`。
    pub fn new(settings: ResidentSettings, state: AppState) -> Result<Self, ResidentSettingsError> {
        settings.validate()?;
        Ok(Self::build(
            settings,
            state,
            Arc::new(PlacementState::disabled()),
            None,
        ))
    }

    /// 构造接入 Fabric 放置与跨节点通信的运行期；放置 watch 循环由调用方另行启动。
    pub(crate) fn with_fabric(
        settings: ResidentSettings,
        state: AppState,
        fabric: FabricHandle,
    ) -> Self {
        let placement = PlacementState::clustered(fabric.local_id(), tokio::time::Instant::now())
            .single_process(!fabric.is_in_cluster());
        Self::build(settings, state, Arc::new(placement), Some(fabric))
    }

    fn build(
        settings: ResidentSettings,
        state: AppState,
        placement: Arc<PlacementState>,
        fabric: Option<FabricHandle>,
    ) -> Self {
        let table = ResidentTable::new(settings.capacity_instances, settings.capacity_id_bytes)
            .with_mailbox_bytes(settings.capacity_mailbox_bytes);
        let notify_tasks = Arc::new(Semaphore::new(settings.capacity_instances));
        Self {
            settings,
            table: Arc::new(table),
            command_process: kxed_core::command::CommandProcess::is_active(&state),
            state,
            fence: Arc::new(FenceSource::new()),
            metrics: Arc::new(ResidentMetrics::default()),
            placement,
            fabric,
            activation: None,
            closed: watch::channel(false).0,
            admitting: AtomicBool::new(true),
            notify_tasks,
        }
    }

    pub(crate) fn is_in_command_process(&self) -> bool {
        self.command_process
    }

    /// 基于当前运行期实例构造指向 `id` 的 [`ResidentRef`]；非法 `id` 推迟到实际调用时返回 `InvalidId`。
    pub fn resident<R: Resident>(self: &Arc<Self>, id: impl Into<String>) -> ResidentRef<R> {
        ResidentRef::new(Some(Arc::clone(self)), ResidentId::new(id.into()))
    }

    /// 导出 `kxed_resident_*` 与 `kxed_placement_*` 的 Prometheus 文本格式指标。
    pub fn render_metrics(&self) -> String {
        let mut output = self.metrics.render(
            self.table.active(),
            self.settings.capacity_instances,
            self.table.mailbox_depth(),
            self.table.mailbox_bytes_in_use(),
        );
        self.placement.metrics().set_fence_skew(self.fence.skew());
        output.push_str(&self.placement.metrics().render());
        output
    }

    /// 进程未安装 `ResidentService` 时导出的零值基准指标文本。
    pub fn idle_metrics() -> String {
        let mut output = ResidentMetrics::default().render(
            0,
            ResidentSettings::default().capacity_instances,
            0,
            0,
        );
        let placement = crate::resident::placement::PlacementMetrics::default();
        placement.set_primed(true);
        placement.set_takeover_settled(true);
        output.push_str(&placement.render());
        output
    }

    /// 返回当前运行期的 `kxed_resident_*` 类型化指标快照。
    pub fn metrics_snapshot(&self) -> ResidentMetricsSnapshot {
        self.metrics.snapshot(
            self.table.active(),
            self.settings.capacity_instances,
            self.table.mailbox_depth(),
            self.table.mailbox_bytes_in_use(),
        )
    }

    /// 返回当前放置子系统的 `kxed_placement_*` 类型化指标快照。
    pub fn placement_metrics_snapshot(&self) -> PlacementMetricsSnapshot {
        self.placement.metrics().set_fence_skew(self.fence.skew());
        self.placement.metrics().snapshot()
    }

    /// 当前在本进程处于激活态的实体数量。
    pub fn active(&self) -> usize {
        self.table.active()
    }

    pub(crate) fn notify_task_budget(&self) -> &Arc<Semaphore> {
        &self.notify_tasks
    }

    /// 订阅放置视图变更信号，供持有外部实体清单的业务配合 [`crate::resident::ResidentRef::is_owned_local`] 按需触发预热激活。
    pub fn subscribe_placement(&self) -> PlacementWatch {
        PlacementWatch::new(self.placement.subscribe_epoch())
    }

    pub(crate) fn placement_epoch(&self) -> u64 {
        self.placement.epoch()
    }

    /// 仅在本地表内查找已激活实体，不触发冷激活。
    pub(crate) fn find<R: Resident>(&self, id: &ResidentId) -> Option<ResidentHandle> {
        let key = ResidentKey {
            kind: R::KEY,
            id: id.clone(),
        };
        let digest = id.digest::<R>();
        self.table.get(&key, &digest)
    }

    pub(crate) fn metrics(&self) -> &Arc<ResidentMetrics> {
        &self.metrics
    }

    pub(crate) fn fence(&self) -> &Arc<FenceSource> {
        &self.fence
    }

    pub(crate) fn settings(&self) -> &ResidentSettings {
        &self.settings
    }

    pub(crate) fn placement(&self) -> Arc<PlacementState> {
        self.placement.clone()
    }

    pub(crate) fn table(&self) -> Arc<ResidentTable> {
        self.table.clone()
    }

    pub(crate) fn fabric(&self) -> Option<&FabricHandle> {
        self.fabric.as_ref()
    }

    /// 测试专用：启用集群放置并开启单进程零 RTT 短路，由调用方手动推进 `PlacementState` 构造归属迁移场景。
    #[cfg(test)]
    pub(crate) fn for_clustered_test(
        settings: ResidentSettings,
        state: AppState,
        local: NodeId,
    ) -> (Self, Arc<PlacementState>) {
        let placement = Arc::new(
            PlacementState::clustered(local, tokio::time::Instant::now()).single_process(true),
        );
        (
            Self::build(settings, state, placement.clone(), None),
            placement,
        )
    }

    /// 测试专用：启用集群放置且要求冷激活经过接管门控。
    #[cfg(test)]
    pub(crate) fn for_gated_test(
        settings: ResidentSettings,
        state: AppState,
        local: NodeId,
    ) -> (Self, Arc<PlacementState>) {
        let placement = Arc::new(PlacementState::clustered(
            local,
            tokio::time::Instant::now(),
        ));
        (
            Self::build(settings, state, placement.clone(), None),
            placement,
        )
    }

    /// 测试专用：接入真实 `FabricHandle` 发送跨节点请求，同时将放置结果固定为 `Foreign(target)`。
    #[cfg(test)]
    pub(crate) fn with_fixed_foreign(
        settings: ResidentSettings,
        state: AppState,
        fabric: FabricHandle,
        target: NodeId,
    ) -> Self {
        let placement = PlacementState::fixed_foreign(fabric.local_id(), target);
        Self::build(settings, state, Arc::new(placement), Some(fabric))
    }
}
