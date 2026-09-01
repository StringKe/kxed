//! `ResidentService`：本机唯一的 Resident 运行期，resolve、本地投递、冷激
//! 活与全局 `ACTIVE` 安装都在这里；与 `crates/event/src/service.rs` 的
//! `ACTIVE_EVENT` 同形。

use crate::actor::{self, ActorArgs};
use crate::error::ResidentError;
use crate::metrics::{ActivateRejectReason, ResidentMetrics, ResidentMetricsSnapshot};
use crate::settings::ResidentSettings;
use crate::table::{ReserveError, ResidentHandle, ResidentKey, ResidentSlot, ResidentTable};
use crate::{Resident, ResidentId, ResidentRef};
use kxed_core::plugin::AppState;
use parking_lot::RwLock;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, LazyLock, Weak};
use tokio::sync::{mpsc, Notify};

static ACTIVE_RESIDENT: LazyLock<RwLock<Weak<ResidentService>>> =
    LazyLock::new(|| RwLock::new(Weak::new()));

/// 本机 Resident 运行期；一个进程只有一个安装成 `ACTIVE` 的实例，但测试可以
/// 直接持有 `Arc<ResidentService>` 而不安装它，用 [`ResidentService::of`]
/// 构造 [`ResidentRef`]，避免多个 `#[test]` 争用同一个进程级全局。
pub struct ResidentService {
    settings: ResidentSettings,
    table: Arc<ResidentTable>,
    state: AppState,
    fence_source: AtomicU64,
    metrics: Arc<ResidentMetrics>,
    closed: AtomicBool,
}

impl ResidentService {
    /// 构造一个独立的运行期；`ResidentPlugin::start` 经 `PluginStart::provide`
    /// 把它包进 `Arc`，直接持有 service 的测试用 `Arc::new` 自己包一次。
    pub fn new(settings: ResidentSettings, state: AppState) -> Self {
        let table = ResidentTable::new(settings.capacity_instances, settings.capacity_id_bytes);
        Self {
            settings,
            table: Arc::new(table),
            state,
            fence_source: AtomicU64::new(1),
            metrics: Arc::new(ResidentMetrics::default()),
            closed: AtomicBool::new(false),
        }
    }

    /// 从这个具体 service 实例构造一个 [`ResidentRef`]，不经过进程级
    /// `ACTIVE` 查找；给显式持有 service 的测试用。
    pub fn of<R: Resident>(self: &Arc<Self>, id: ResidentId) -> ResidentRef<R> {
        ResidentRef::from_service(Arc::clone(self), id)
    }

    /// Prometheus 文本；`unwrap_or_else(ResidentService::idle_metrics)` 让
    /// 没有 Resident 声明时全部指标行仍以 0 值存在。
    pub fn render_metrics(&self) -> String {
        self.metrics
            .render(self.table.active(), self.settings.capacity_instances)
    }

    /// 进程内没有安装 `ResidentService` 时使用的全 0 指标文本。
    pub fn idle_metrics() -> String {
        ResidentMetrics::default().render(0, ResidentSettings::default().capacity_instances)
    }

    /// 供测试做值断言的类型化指标快照。
    pub fn metrics_snapshot(&self) -> ResidentMetricsSnapshot {
        self.metrics
            .snapshot(self.table.active(), self.settings.capacity_instances)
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

    pub(crate) fn resolve<R: Resident>(
        &self,
        id: &ResidentId,
    ) -> Result<ResidentHandle, ResidentError> {
        if self.is_closed() {
            return Err(ResidentError::Closed);
        }
        let key = ResidentKey {
            kind: R::KIND,
            id: id.clone(),
        };
        let digest = ResidentTable::digest_of(R::NAMESPACE, id.as_str());
        if let Some(handle) = self.table.get(&key, &digest) {
            return Ok(handle);
        }
        let (instance, id_bytes) =
            self.table
                .try_reserve(id.as_str().len())
                .map_err(|_: ReserveError| {
                    self.metrics
                        .record_activate_reject(ActivateRejectReason::Capacity);
                    ResidentError::Busy
                })?;
        let fence = self.fence_source.fetch_add(1, Ordering::Relaxed);
        let (inbox, receiver) = mpsc::channel(self.settings.capacity_mailbox);
        let shutdown = Arc::new(Notify::new());
        let args = ActorArgs {
            id: id.clone(),
            fence,
            receiver,
            shutdown: shutdown.clone(),
            activate_timeout: self.settings.activate_timeout,
            call_timeout: self.settings.call_timeout,
            deactivate_timeout: self.settings.deactivate_timeout,
            state: self.state.clone(),
            metrics: self.metrics.clone(),
            table: self.table.clone(),
            key: key.clone(),
            digest,
        };
        let handle = self.table.insert_if_absent(key, &digest, move || {
            actor::spawn::<R>(args);
            ResidentSlot::new(inbox, shutdown, fence, instance, id_bytes)
        });
        Ok(handle)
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
}

/// 把 `service` 安装为本进程的 `ACTIVE` Resident 运行期；已安装另一个实例
/// 时拒绝，与 `crates/event` 的 `install_active` 同一约束。
pub(crate) fn install_active(service: &Arc<ResidentService>) -> Result<(), &'static str> {
    let mut active = ACTIVE_RESIDENT.write();
    if let Some(current) = active.upgrade() {
        if Arc::ptr_eq(&current, service) {
            return Ok(());
        }
        return Err("another ResidentService is already installed in this process");
    }
    *active = Arc::downgrade(service);
    Ok(())
}

pub(crate) fn clear_active(service: &Arc<ResidentService>) {
    let mut active = ACTIVE_RESIDENT.write();
    let owns_slot = active
        .upgrade()
        .is_none_or(|current| Arc::ptr_eq(&current, service));
    if owns_slot {
        *active = Weak::new();
    }
}

pub(crate) fn active_service() -> Result<Arc<ResidentService>, ResidentError> {
    ACTIVE_RESIDENT
        .read()
        .upgrade()
        .ok_or(ResidentError::Closed)
}
