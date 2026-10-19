//! `ResidentService`：本机的 Resident 运行期，resolve、本地投递与冷激活都在这里。
//! `ResidentPlugin` 把它 provide 进 `AppState`，调用方经 `AppCtxResidents` 取用。

use crate::fence::FenceSource;
use crate::metrics::{ResidentMetrics, ResidentMetricsSnapshot};
use crate::placement::{PlacementMetricsSnapshot, PlacementState, PlacementWatch};
use crate::settings::{ResidentSettings, ResidentSettingsError};
use crate::table::{ResidentHandle, ResidentKey, ResidentTable};
use crate::{Resident, ResidentId, ResidentRef};
use kxed_core::plugin::AppState;
use kxed_fabric::FabricHandle;
#[cfg(test)]
use kxed_fabric::NodeId;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::{watch, Semaphore};

pub(crate) mod inbound;
mod route;

/// `wait_drained` 的轮询间隔，与 `table.rs` 的 `WAIT_ABSENT_POLL` 同粒度：
/// 没有停用完成通知信道，预算本身才是这条等待的硬上限。
const DRAIN_POLL: Duration = Duration::from_millis(5);

pub(crate) use route::{RouteError, RouteTarget};

/// 本机 Resident 运行期；应用经 `AppState` 取得，测试可以直接持有 `Arc<ResidentService>`
/// 并用 [`ResidentService::resident`] 构造 [`ResidentRef`]。
pub struct ResidentService {
    settings: ResidentSettings,
    table: Arc<ResidentTable>,
    state: AppState,
    fence: Arc<FenceSource>,
    metrics: Arc<ResidentMetrics>,
    placement: Arc<PlacementState>,
    fabric: Option<FabricHandle>,
    /// drain 用 `watch` 而不是 `AtomicBool`：后台的 claim 握手与 notify 转发
    /// 任务不在 managed task 组里，它们需要一个可以 await 的取消点。
    closed: watch::Sender<bool>,
    /// `begin_drain` 之后是否还接纳新的冷激活与新的接管握手；已激活实体不受
    /// 影响，它们要继续服务到 `drain` 真正开始停用为止。
    admitting: AtomicBool,
    /// 入站 notify 派生的后台任务预算。`dispatch_notify` spawn 之后立刻归还传输
    /// 层 credit，没有这道闸门时并发任务数只受对端发送速率约束。口径与进行中的
    /// 接管握手 key 数一致，都取 `residents.capacity.instances`。
    notify_tasks: Arc<Semaphore>,
    /// 所在进程是运维命令的进程，构造时判定一次；`ctx.resident()` 每次调用只读这个字段。
    command_process: bool,
}

impl Drop for ResidentService {
    fn drop(&mut self) {
        // actor 持有 table，最后一个 service 消失不会自动关掉 inbox，必须显式广播撤销与停止。
        self.drain();
    }
}

impl ResidentService {
    /// 构造一个不接入放置的独立运行期：没有 `FabricHandle` 就没有集群概念，`route()` 恒为 `Local`。
    /// 设置与 `ResidentPlugin::build` 一样先过 `validate()`：越界值（如 mailbox 为 0）
    /// 否则要到首次冷激活才在调用方 task 里 panic。
    pub fn new(settings: ResidentSettings, state: AppState) -> Result<Self, ResidentSettingsError> {
        settings.validate()?;
        Ok(Self::build(
            settings,
            state,
            Arc::new(PlacementState::disabled()),
            None,
        ))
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
            closed: watch::channel(false).0,
            admitting: AtomicBool::new(true),
            notify_tasks,
        }
    }

    pub(crate) fn is_in_command_process(&self) -> bool {
        self.command_process
    }

    /// 从这个具体 service 实例构造一个 [`ResidentRef`]，与 `AppCtxResidents::resident` 同名同参：收 `impl Into<String>`（[`ResidentId`] 也可），
    /// 非法 id 推迟到调用时返回 `InvalidId`；不检查 drain，也不按命令进程交出空句柄，供直接持有 service 的 Plugin 与测试使用。
    pub fn resident<R: Resident>(self: &Arc<Self>, id: impl Into<String>) -> ResidentRef<R> {
        ResidentRef::new(Some(Arc::clone(self)), ResidentId::new(id.into()))
    }

    /// Prometheus 文本；`unwrap_or_else(ResidentService::idle_metrics)` 让没
    /// 有 Resident 声明时全部指标行仍以 0 值存在。`kxed_placement_*` 与
    /// `kxed_resident_*` 共享这一个 host 拼接点。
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

    /// 进程内没有安装 `ResidentService` 时使用的指标文本；没有放置就没有
    /// bootstrap 阶段，`kxed_placement_primed` 与 `PlacementState::disabled()` 一样为 1。
    pub fn idle_metrics() -> String {
        let mut output = ResidentMetrics::default().render(
            0,
            ResidentSettings::default().capacity_instances,
            0,
            0,
        );
        let placement = crate::placement::PlacementMetrics::default();
        placement.set_primed(true);
        placement.set_takeover_settled(true);
        output.push_str(&placement.render());
        output
    }

    /// 供测试做值断言的类型化指标快照。
    pub fn metrics_snapshot(&self) -> ResidentMetricsSnapshot {
        self.metrics.snapshot(
            self.table.active(),
            self.settings.capacity_instances,
            self.table.mailbox_depth(),
            self.table.mailbox_bytes_in_use(),
        )
    }

    /// 供测试做值断言的放置指标快照（`kxed_placement_*`）。
    pub fn placement_metrics_snapshot(&self) -> PlacementMetricsSnapshot {
        self.placement.metrics().set_fence_skew(self.fence.skew());
        self.placement.metrics().snapshot()
    }

    /// 当前在本机激活的实体数。
    pub fn active(&self) -> usize {
        self.table.active()
    }

    pub fn is_closed(&self) -> bool {
        *self.closed.borrow()
    }

    /// 后台任务（claim 握手、notify 转发）的取消信号；drain 之后它们不再触达
    /// Fabric 与 `AppState`。
    pub(crate) fn closed_signal(&self) -> watch::Receiver<bool> {
        self.closed.subscribe()
    }

    /// drain 的第一步：停止接纳新的冷激活与新的接管握手，但已激活实体继续
    /// 服务、继续可写。业务因此还能在自己被停用之前把最后一批调用处理完。
    pub fn begin_drain(&self) {
        self.admitting.store(false, Ordering::Release);
    }

    /// 冷激活准入闸门；`route()` 只在「本机没有 slot」的分支上查它。
    pub(crate) fn is_admitting(&self) -> bool {
        self.admitting.load(Ordering::Acquire)
    }

    /// 广播关停信号并立刻返回；各实体的收尾由各自 actor 任务异步完成，这
    /// 里不等待。`send_replace` 的旧值保证重复调用只广播一次，天然幂等。
    pub fn drain(&self) {
        self.begin_drain();
        self.placement.close_subscriptions();
        if !self.closed.send_replace(true) {
            self.table.notify_shutdown_all();
        }
    }

    /// 在 `budget` 内等待全部实体停用完毕。`drain()` 只广播信号，没有这道屏障
    /// 时 plugin drain 会在 `deactivate` 还没跑之前返回，进程随后整体退出把它们
    /// 全部丢弃。返回 false 表示预算耗尽，调用方仍然继续关停。
    pub async fn wait_drained(&self, budget: Duration) -> bool {
        tokio::time::timeout(budget, async {
            while self.table.active() != 0 {
                tokio::time::sleep(DRAIN_POLL).await;
            }
        })
        .await
        .is_ok()
    }

    /// 强制取消全部在册 actor。同步返回，调用方随后必须 `join_actors` 才能声称
    /// 收口：abort 只是请求取消，future 的析构发生在它下一次被 poll 的时候。
    pub fn abort_actors(&self) {
        self.table.abort_actors();
    }

    /// 在 `budget` 内等待全部 actor 与后台任务的 future 真正结束；返回 false 表示
    /// 预算耗尽，此刻仍有 future 在跑。`drain()` 与 `wait_drained()` 只覆盖「实体
    /// 自愿收尾完毕」，这条覆盖「框架自己持有的 task 都已析构」。
    pub async fn join_actors(&self, budget: Duration) -> bool {
        self.table.join_actors(budget).await
    }

    /// 入站 notify 后台任务的准入许可；拿不到就丢弃这一条，不排队也不无界 spawn。
    pub(crate) fn notify_task_budget(&self) -> &Arc<Semaphore> {
        &self.notify_tasks
    }

    /// 订阅放置视图变化。框架不保存实体清单，无法在获得归属时自动激活；业务用
    /// 这个信号加 [`crate::ResidentRef::is_owned_locally`] 扫描自己的清单，对归本
    /// 机且尚未激活的 key 发一次 `notify` 触发 `activate`。
    pub fn subscribe_placement(&self) -> PlacementWatch {
        PlacementWatch::new(self.placement.subscribe_epoch())
    }

    pub(crate) fn placement_epoch(&self) -> u64 {
        self.placement.epoch()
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
            kind: R::KEY,
            id: id.clone(),
        };
        let digest = id.digest::<R>();
        self.table.get(&key, &digest)
    }

    pub(crate) fn metrics(&self) -> &Arc<ResidentMetrics> {
        &self.metrics
    }

    /// 本进程的 fence 发放源；接管握手要把它的高水位回给新 owner，新 owner
    /// 也要把学到的前任高水位写回这里。
    pub(crate) fn fence(&self) -> &Arc<FenceSource> {
        &self.fence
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

    /// 测试专用：与 [`Self::for_clustered_test`] 相同但不声明单进程，冷激活必须经接管
    /// 门控；没有 fabric，发起的握手会立刻放弃占位。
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
