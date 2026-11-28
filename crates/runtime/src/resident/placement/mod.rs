//! 进程级放置视图、租约生命周期与准入状态。

use crate::fabric::NodeId;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tokio::time::Instant;

pub(crate) mod claim;
pub(crate) mod handover;
mod lease;
mod locate;
mod metrics;
mod subscribe;
#[cfg(test)]
mod tests;
mod view;
pub(crate) mod watch;

use lease::PlacementLease;
pub(crate) use locate::Locate;
pub use metrics::PlacementMetricsSnapshot;
pub(crate) use metrics::{ClaimOutcome, PlacementMetrics};
pub use subscribe::PlacementWatch;
pub(crate) use view::PlacementView;

/// 本进程的放置状态：持有租约、当前视图与 `kxed_placement_*` 指标；未接入集群时恒定放行本地调用。
pub(crate) struct PlacementState {
    clustering_enabled: bool,
    /// `fabric.seeds` 为空且从未观察到任何对端时允许零 RTT 激活；一旦成员列表出现其他节点即永久关闭（[`Self::observe_cluster_peers`]）。
    single_process: AtomicBool,
    lease: PlacementLease,
    view: parking_lot::RwLock<Arc<PlacementView>>,
    /// 当前视图的 epoch 原子镜像，供 `verified_epoch` 命中路径免锁读取。
    view_epoch: AtomicU64,
    metrics: Arc<PlacementMetrics>,
    /// 放置状态构造时刻，作为接管门控静默窗口的起始下界之一。
    ready_at: Instant,
    /// 自进程启动以来是否已完成首次租约刷新；在 [`Self::refresh_lease`] 成功时单向置真。
    primed: AtomicBool,
    /// 当前失效周期的全量回收是否已触发；续约成功时复位。
    lease_teardown: AtomicBool,
    /// 最近一次获得有效租约的时刻（首次续约或租约失效后恢复），接管静默窗口从此重新起算。
    quiet_since: parking_lot::Mutex<Instant>,
    /// 租约代次，每次从租约失效恢复时递增，供接管门控与激活凭证识别进程冻结期内的潜在迁移。
    lease_generation: AtomicU64,
    /// `primed` 置真时唤醒等待首次就绪的调用方。
    primed_notify: tokio::sync::Notify,
    /// 视图 epoch 变更广播通道，仅在 epoch 实际推进时通知订阅者；service 排空时取走发送端以结束外部订阅循环。
    epoch_tx: parking_lot::Mutex<Option<tokio::sync::watch::Sender<u64>>>,
    /// 是否曾发布过包含本机的健康视图；未托管过实体的进程在停机时跳过交接等待。
    hosted: AtomicBool,
}

fn epoch_channel() -> parking_lot::Mutex<Option<tokio::sync::watch::Sender<u64>>> {
    parking_lot::Mutex::new(Some(tokio::sync::watch::channel(0).0))
}

impl PlacementState {
    pub(crate) fn disabled() -> Self {
        let now = Instant::now();
        let state = Self {
            clustering_enabled: false,
            single_process: AtomicBool::new(true),
            lease: PlacementLease::new(now),
            view: parking_lot::RwLock::new(Arc::new(PlacementView::bootstrap(NodeId(0), now))),
            view_epoch: AtomicU64::new(0),
            metrics: Arc::new(PlacementMetrics::default()),
            ready_at: now,
            primed: AtomicBool::new(true),
            lease_teardown: AtomicBool::new(false),
            quiet_since: parking_lot::Mutex::new(now),
            lease_generation: AtomicU64::new(0),
            primed_notify: tokio::sync::Notify::new(),
            epoch_tx: epoch_channel(),
            hosted: AtomicBool::new(false),
        };
        state.metrics.set_primed(true);
        state.metrics.set_takeover_settled(true);
        state
    }

    pub(crate) fn clustered(local: NodeId, now: Instant) -> Self {
        Self {
            clustering_enabled: true,
            single_process: AtomicBool::new(false),
            lease: PlacementLease::new(now),
            view: parking_lot::RwLock::new(Arc::new(PlacementView::bootstrap(local, now))),
            view_epoch: AtomicU64::new(0),
            metrics: Arc::new(PlacementMetrics::default()),
            ready_at: now,
            primed: AtomicBool::new(false),
            lease_teardown: AtomicBool::new(false),
            quiet_since: parking_lot::Mutex::new(now),
            lease_generation: AtomicU64::new(0),
            primed_notify: tokio::sync::Notify::new(),
            epoch_tx: epoch_channel(),
            hosted: AtomicBool::new(false),
        }
    }

    pub(crate) fn single_process(self, single_process: bool) -> Self {
        self.single_process.store(single_process, Ordering::Release);
        self
    }

    /// 观察到远端成员加入集群后单向关闭单进程零 RTT 短路，防止瞬时成员抖动误跳过接管门控。
    pub(crate) fn observe_cluster_peers(&self) {
        self.single_process.store(false, Ordering::Release);
    }

    pub(crate) fn is_single_process(&self) -> bool {
        self.single_process.load(Ordering::Acquire)
    }

    pub(crate) fn lease_generation(&self) -> u64 {
        self.lease_generation.load(Ordering::Acquire)
    }

    pub(crate) fn metrics(&self) -> &Arc<PlacementMetrics> {
        &self.metrics
    }

    /// 接管门控的等待起点：取进程就绪时刻与 `quiet_since` 中的较晚者。
    fn ready_at(&self) -> Instant {
        self.ready_at.max(*self.quiet_since.lock())
    }

    fn view(&self) -> Arc<PlacementView> {
        self.view.read().clone()
    }

    /// 在健康视图下续期租约；若从租约过期状态恢复则递增代次并重置静默起点，首次续约时唤醒所有启动等待方。
    pub(crate) fn refresh_lease(&self, now: Instant, ttl: Duration) {
        if self.lease_lapsed(now) {
            *self.quiet_since.lock() = now;
            self.lease_generation.fetch_add(1, Ordering::AcqRel);
        }
        self.lease.refresh(now, ttl);
        self.lease_teardown.store(false, Ordering::Release);
        if !self.primed.swap(true, Ordering::AcqRel) {
            *self.quiet_since.lock() = now;
            self.metrics.set_primed(true);
            self.primed_notify.notify_waiters();
        }
    }

    /// 对端时钟领先证明本机单调钟曾停滞时立即撤销租约，交由 watch 循环回收全部本地实体。
    pub(crate) fn revoke_lease(&self) {
        self.lease.revoke();
    }

    /// 在 `deadline` 前等待首次租约就绪；先注册 `notified()` 再读取状态，避免并发置真时遗漏唤醒。
    pub(crate) async fn wait_primed(&self, deadline: Instant) -> bool {
        let notified = self.primed_notify.notified();
        if self.primed.load(Ordering::Acquire) {
            return true;
        }
        let Some(remaining) = deadline.checked_duration_since(Instant::now()) else {
            return self.primed.load(Ordering::Acquire);
        };
        let _ = tokio::time::timeout(remaining, notified).await;
        self.primed.load(Ordering::Acquire)
    }

    /// 校验指定代次的激活是否仍受当前有效租约保护；代次变化说明中途发生过租约过期，即使后续续约也判定为已失效。
    pub(crate) fn lease_held(&self, generation: u64, now: Instant) -> bool {
        !self.clustering_enabled
            || (self.lease.valid(now)
                && self.lease_generation.load(Ordering::Acquire) == generation)
    }

    /// 当前租约的单调钟到期时刻；未启用集群时返回 `None`。
    pub(crate) fn lease_deadline(&self) -> Option<Instant> {
        self.clustering_enabled.then(|| self.lease.deadline())
    }

    /// 已完成首次就绪但当前租约已过期；watch 循环据此在续约前将本机已激活实体全部标记为 `Relocated`。
    pub(crate) fn lease_lapsed(&self, now: Instant) -> bool {
        self.primed.load(Ordering::Acquire) && !self.lease.valid(now)
    }

    /// 标记当前失效周期开始执行全量回收；同一失效周期内仅首次调用返回 `true`。
    pub(crate) fn begin_lease_teardown(&self) -> bool {
        !self.lease_teardown.swap(true, Ordering::AcqRel)
    }

    /// 发布新视图并同步指标与 `view_epoch`，在续期租约前使先前的 `verified_epoch` 缓存失效。
    pub(crate) fn publish(&self, next: PlacementView) {
        let epoch = next.epoch();
        self.metrics.set_epoch(epoch);
        self.metrics.set_candidates(next.nodes().len());
        self.metrics.set_degraded(next.is_degraded());
        self.metrics.set_left_at_evict(next.left_at_evicted());
        if next.hosts_local() {
            self.hosted.store(true, Ordering::Release);
        }
        *self.view.write() = Arc::new(next);
        self.view_epoch.store(epoch, Ordering::Release);
        if let Some(sender) = self.epoch_tx.lock().as_ref() {
            sender.send_if_modified(|current| {
                let changed = *current != epoch;
                *current = epoch;
                changed
            });
        }
    }

    pub(crate) fn was_hosted(&self) -> bool {
        self.hosted.load(Ordering::Acquire)
    }

    pub(crate) fn epoch(&self) -> u64 {
        self.view_epoch.load(Ordering::Acquire)
    }

    /// 订阅视图 epoch 变更；关闭后返回发送端已释放的接收器，首次 `changed()` 立即返回错误。
    pub(crate) fn subscribe_epoch(&self) -> tokio::sync::watch::Receiver<u64> {
        if let Some(sender) = self.epoch_tx.lock().as_ref() {
            return sender.subscribe();
        }
        tokio::sync::watch::channel(self.epoch()).1
    }

    pub(crate) fn close_subscriptions(&self) {
        self.epoch_tx.lock().take();
    }
}
