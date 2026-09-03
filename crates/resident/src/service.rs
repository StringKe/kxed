//! `ResidentService`：本机唯一的 Resident 运行期，resolve、本地投递、冷激
//! 活与全局 `ACTIVE` 安装都在这里；与 `crates/event/src/service.rs` 的
//! `ACTIVE_EVENT` 同形。

use crate::metrics::{ResidentMetrics, ResidentMetricsSnapshot};
use crate::placement::{PlacementMetricsSnapshot, PlacementState};
use crate::settings::ResidentSettings;
use crate::table::{ResidentHandle, ResidentKey, ResidentTable};
use crate::{Resident, ResidentId, ResidentRef};
use kxed_core::plugin::AppState;
use kxed_fabric::FabricHandle;
#[cfg(test)]
use kxed_fabric::NodeId;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;

mod active;
pub(crate) mod inbound;
mod route;

pub(crate) use active::{active_service, clear_active, install_active};
pub(crate) use route::{RouteError, RouteTarget};

/// 本机 Resident 运行期；一个进程只有一个安装成 `ACTIVE` 的实例，但测试可以
/// 直接持有 `Arc<ResidentService>` 而不安装它，用 [`ResidentService::of`]
/// 构造 [`ResidentRef`]，避免多个 `#[test]` 争用同一个进程级全局。
pub struct ResidentService {
    settings: ResidentSettings,
    table: Arc<ResidentTable>,
    state: AppState,
    fence_source: AtomicU64,
    metrics: Arc<ResidentMetrics>,
    placement: Arc<PlacementState>,
    fabric: Option<FabricHandle>,
    closed: AtomicBool,
}

impl ResidentService {
    /// 构造一个独立的运行期，不接入放置：没有 `FabricHandle` 就没有集群概
    /// 念，`route()` 恒为 `Local`。直接持有 service 的测试用 `Arc::new` 自
    /// 己包一次；`ResidentPlugin::start` 经 `provide`。
    pub fn new(settings: ResidentSettings, state: AppState) -> Self {
        Self::build(settings, state, Arc::new(PlacementState::disabled()), None)
    }

    /// 接入放置的运行期；`ResidentPlugin::start` 与真实生产路径都经这条构
    /// 造。watch loop 由调用方另行 spawn；`fabric` 同时留作出站路由
    /// （`reference.rs`）向非本机 owner 发 `ask`/`tell_acked` 用。
    pub(crate) fn with_fabric(
        settings: ResidentSettings,
        state: AppState,
        fabric: FabricHandle,
    ) -> Self {
        let placement = PlacementState::clustered(fabric.local_id(), tokio::time::Instant::now())
            .single_process(!fabric.is_clustered());
        Self::build(settings, state, Arc::new(placement), Some(fabric))
    }

    fn build(
        settings: ResidentSettings,
        state: AppState,
        placement: Arc<PlacementState>,
        fabric: Option<FabricHandle>,
    ) -> Self {
        let table = ResidentTable::new(settings.capacity_instances, settings.capacity_id_bytes);
        let now_secs = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs();
        let epoch_secs = match &fabric {
            Some(f) if f.local_generation() > 1_000_000_000_000 => f.local_generation() / 1000,
            _ => now_secs,
        };
        let initial_fence = (epoch_secs << 32) | 1;
        Self {
            settings,
            table: Arc::new(table),
            state,
            fence_source: AtomicU64::new(initial_fence),
            metrics: Arc::new(ResidentMetrics::default()),
            placement,
            fabric,
            closed: AtomicBool::new(false),
        }
    }

    /// 从这个具体 service 实例构造一个 [`ResidentRef`]，不经过进程级
    /// `ACTIVE` 查找；给显式持有 service 的测试用。
    pub fn of<R: Resident>(self: &Arc<Self>, id: ResidentId) -> ResidentRef<R> {
        ResidentRef::from_service(Arc::clone(self), id)
    }

    /// Prometheus 文本；`unwrap_or_else(ResidentService::idle_metrics)` 让没
    /// 有 Resident 声明时全部指标行仍以 0 值存在。`kxed_placement_*` 与
    /// `kxed_resident_*` 共享这一个 host 拼接点。
    pub fn render_metrics(&self) -> String {
        let mut output = self
            .metrics
            .render(self.table.active(), self.settings.capacity_instances);
        output.push_str(&self.placement.metrics().render());
        output
    }

    /// 进程内没有安装 `ResidentService` 时使用的全 0 指标文本。
    pub fn idle_metrics() -> String {
        let mut output =
            ResidentMetrics::default().render(0, ResidentSettings::default().capacity_instances);
        output.push_str(&crate::placement::PlacementMetrics::default().render());
        output
    }

    /// 供测试做值断言的类型化指标快照。
    pub fn metrics_snapshot(&self) -> ResidentMetricsSnapshot {
        self.metrics
            .snapshot(self.table.active(), self.settings.capacity_instances)
    }

    /// 供测试做值断言的放置指标快照（`kxed_placement_*`）。
    pub fn placement_metrics_snapshot(&self) -> PlacementMetricsSnapshot {
        self.placement.metrics().snapshot()
    }

    /// 当前在本机激活的实体数。
    pub fn active(&self) -> usize {
        self.table.active()
    }

    pub fn is_closed(&self) -> bool {
        self.closed.load(Ordering::Acquire)
    }

    /// 广播关停信号并立刻返回；各实体的收尾由各自 actor 任务异步完成，这
    /// 里不等待。`closed` 用 `swap` 保证重复调用只广播一次，天然幂等。
    pub fn drain(&self) {
        if !self.closed.swap(true, Ordering::AcqRel) {
            self.table.notify_shutdown_all();
        }
    }

    /// `drain` 与 `shutdown` 在本 slice 是同一件事：没有跨节点交接协议要
    /// 在两个阶段之间完成。
    pub fn shutdown(&self) {
        self.drain();
    }

    /// 不触发冷激活的查找；`ResidentRef::stop` 用它区分「实体不存在」与
    /// 「实体存在但需要停用」。
    pub(crate) fn find<R: Resident>(&self, id: &ResidentId) -> Option<ResidentHandle> {
        let key = ResidentKey {
            kind: R::KIND,
            id: id.clone(),
        };
        let digest = ResidentTable::digest_of(R::NAMESPACE, id.as_str());
        self.table.get(&key, &digest)
    }

    pub(crate) fn metrics(&self) -> &Arc<ResidentMetrics> {
        &self.metrics
    }

    pub(crate) fn settings(&self) -> &ResidentSettings {
        &self.settings
    }

    /// `ResidentPlugin::start` 用它把放置状态交给 `placement::watch::run`；
    /// 不对业务公开——放置属于框架内部机制，不进 `kxed::prelude`。
    pub(crate) fn placement(&self) -> Arc<PlacementState> {
        self.placement.clone()
    }

    pub(crate) fn table(&self) -> Arc<ResidentTable> {
        self.table.clone()
    }

    /// 出站路由（`reference.rs`）用它向非本机 owner 发 `ask`/`tell_acked`；
    /// `ResidentService::new` 构造的独立运行期没有集群概念，恒为 `None`，
    /// `route()` 也恒为 `Local`，两者一致，调用方不会真的走到 `None` 分支。
    pub(crate) fn fabric(&self) -> Option<&FabricHandle> {
        self.fabric.as_ref()
    }

    /// 测试专用：接入集群但不接 `FabricHandle`、不 spawn watch loop，调用方
    /// 拿着返回的 `Arc<PlacementState>` 手动驱动视图，构造「本机不再是
    /// owner」的场景。没有 fabric 就没有前任可探测，接管门控按单进程短路。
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

    /// 测试专用：真实接 `FabricHandle`（出站会走真实 `ask`/`tell_acked`），
    /// 但放置结果恒为 `Foreign(target)`，不依赖真实 gossip 收敛的时序。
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
