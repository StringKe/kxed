//! 放置视图与 `locate_new`/`locate_existing` 准入闸门（docs/RESIDENT.md 第 5 节）。归属不是被存储的，是被 HRW 计算
//! 出来的：这里只维护「本进程当前看到的候选集长什么样」与「这次调用是否被
//! 允许」，不做任何跨进程通信——那是 [`watch`] 与更后面的 wire slice 的事。

use kxed_fabric::NodeId;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tokio::time::Instant;

pub(crate) mod claim;
pub(crate) mod handover;
mod lease;
mod metrics;
mod subscribe;
#[cfg(test)]
mod tests;
mod view;
pub(crate) mod watch;

use lease::PlacementLease;
pub use metrics::PlacementMetricsSnapshot;
pub(crate) use metrics::{ClaimOutcome, PlacementMetrics};
pub use subscribe::PlacementWatch;
pub(crate) use view::PlacementView;

/// 一次放置判定的结果：本机是否是 owner，不是则直接给出当前视图认为的
/// owner——「判定」与「选目标」在同一次 `view()` 读取里一次性做完，不拆成
/// 两次独立快照，两次读取之间视图可能已经变了。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Locate {
    /// 附带 admit 时读到的 epoch，用来给新建的 slot 预置 `verified_epoch`，
    /// 避免它在下一次调用时立刻发生一次可以避免的 HRW 重算。
    Local(u64),
    /// 当前视图判定的 owner 不是本机；调用方据此决定是走远端 `ask` 还是把
    /// 请求判成 `NotOwner`——本类型本身不携带这个区别，由调用方选择。
    Foreign(NodeId),
    LeaseExpired,
    Degraded,
    /// 自进程启动以来还没成功刷新过第一次租约（`!primed`）：这是「还不知道
    /// 谁是 owner」，不是「判定为不可用」，调用方应等
    /// [`PlacementState::wait_primed`]，不计入 `kxed_placement_lease_expire_total`。
    Bootstrapping,
}

/// 一个进程的放置状态：租约 + 当前视图 + `kxed_placement_*` 指标。没有
/// `FabricHandle` 的构造路径（[`PlacementState::disabled`]）admit 恒为真，
/// 行为与放置 slice 之前完全一致。
pub(crate) struct PlacementState {
    clustering_enabled: bool,
    /// `fabric.seeds` 为空且从未观察到任何对端：进程按定义没有前任可探测，可以
    /// 零 RTT 激活。这是「不发探测」唯一允许的短路，不能用「当前视图只有本机」
    /// 代替；一旦 gossip 里出现别的活成员就永久作废（[`Self::observe_cluster_peers`]）。
    single_process: AtomicBool,
    lease: PlacementLease,
    view: parking_lot::RwLock<Arc<PlacementView>>,
    /// `view` 的 epoch 镜像，让 `verified_epoch` 命中路径不取读锁、不 clone Arc。
    view_epoch: AtomicU64,
    metrics: Arc<PlacementMetrics>,
    /// 进程构造这份放置状态的时刻；接管门控（`claim.rs`）步骤 1 的等待锚
    /// 之一，覆盖「视图早已稳定但进程刚重启」时不能误判成零 RTT 的场景。
    ready_at: Instant,
    /// 自进程启动以来是否成功刷新过一次租约；`disabled()` 恒为 `true`（没
    /// 有 bootstrap 阶段可言），`clustered()` 从 `false` 起步，只在
    /// [`Self::refresh_lease`] 的成功路径翻真，永不复位。
    primed: AtomicBool,
    /// 租约失效后的全量回收是否已经发出；续约成功即复位，保证每次失效只回收一轮。
    lease_teardown: AtomicBool,
    /// 最近一次开始持有租约的时刻（首次续约或从失效中恢复）：此前本进程没有确认过视图或什么都观察不到，
    /// 本机没见过的前任可能仍持有 key，视图看似稳定也不能证明没有前任，接管窗口必须从这里重新起算。
    quiet_since: parking_lot::Mutex<Instant>,
    /// 租约代次，每次从失效中恢复加一。视图 epoch 看不见「冻结期间别的进程接管
    /// 了本机实体」这条变化，接管门控的 `Cleared` 结论必须同时绑定这个代次。
    lease_generation: AtomicU64,
    /// `primed` 从假变真时唤醒的等待者；`tokio::sync::Notify` 的
    /// first-poll-checks-generation 语义保证「创建 `notified()` 到真正
    /// `.await` 之间」这段窗口不会漏掉一次并发的 `notify_waiters()`。
    primed_notify: tokio::sync::Notify,
    /// `publish` 发布的视图 epoch，只在 epoch 变化时推进。业务要在「获得归属」时重建实体，需要
    /// 一个「归属可能变了」的唤醒点；框架不保存实体清单，只能给出这个信号。
    /// service drain 时取走：订阅循环自己持有 service，只靠 drop 发送端永远等不到关闭。
    epoch_tx: parking_lot::Mutex<Option<tokio::sync::watch::Sender<u64>>>,
    /// 发布过含本机的健康视图，只翻真一次；从未进入候选集的进程停机时没有接任者要交接。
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
        // 没有集群就没有 bootstrap 阶段：`primed` 一开始就是真，指标必须与状态
        // 一致，否则单进程部署的面板永远显示「放置面还没就绪」。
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

    /// `ResidentService::with_fabric` 按 `fabric.seeds` 是否为空设置初值。
    pub(crate) fn single_process(self, single_process: bool) -> Self {
        self.single_process.store(single_process, Ordering::Release);
        self
    }

    /// membership 里出现了本机之外的活成员：`fabric.seeds` 为空不再能证明
    /// 「没有前任」（对端可以把本机当 seed 主动 gossip 进来），接管门控必须
    /// 重新生效。只能单向翻假，否则一次瞬时的成员抖动就会把门控重新关掉。
    pub(crate) fn observe_cluster_peers(&self) {
        self.single_process.store(false, Ordering::Release);
    }

    pub(crate) fn is_single_process(&self) -> bool {
        self.single_process.load(Ordering::Acquire)
    }

    /// 当前租约代次；接管门控用它给 `Cleared` 结论加上「租约没有失效过」这条
    /// 前提，见 [`Self::refresh_lease`]。
    pub(crate) fn lease_generation(&self) -> u64 {
        self.lease_generation.load(Ordering::Acquire)
    }

    pub(crate) fn metrics(&self) -> &Arc<PlacementMetrics> {
        &self.metrics
    }

    /// 接管门控的等待锚：进程就绪时刻与 `quiet_since` 中较晚者。
    fn ready_at(&self) -> Instant {
        self.ready_at.max(*self.quiet_since.lock())
    }

    fn view(&self) -> Arc<PlacementView> {
        self.view.read().clone()
    }

    /// watch loop 只在非 degraded 时调用这个函数（见 `watch.rs::tick`），因
    /// 此「成功刷新」本身就是「视图健康」的证据：第一次调用即把 `primed`
    /// 从假翻真，并唤醒所有正在等待首次放置就绪的调用方。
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

    /// 在 `deadline` 之前等待 `primed` 变真；超时仍未 primed 返回 `false`，
    /// 调用方据此判定为终局的 `Unavailable`。`primed` 只会从假变真一次，不
    /// 会复位；先创建 `notified()` 再检查，检查与登记之间翻真的唤醒不会丢失。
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

    /// 某一代次的激活是否仍被租约覆盖（[`crate::ownership::ActivationGuard`] 的
    /// 热路径自检）。代次不匹配表示租约中途失效过，本次激活的内存状态已作废：
    /// 失效窗口里别的进程可能已经接管，续约让 `valid()` 复真也不能翻案。
    pub(crate) fn lease_held(&self, generation: u64, now: Instant) -> bool {
        !self.clustering_enabled
            || (self.lease.valid(now)
                && self.lease_generation.load(Ordering::Acquire) == generation)
    }

    /// 当前租约的到期时刻；未启用集群时没有租约，返回 `None`。续约会把它往后推，等待方到点后须重新判定。
    pub(crate) fn lease_deadline(&self) -> Option<Instant> {
        self.clustering_enabled.then(|| self.lease.deadline())
    }

    /// 租约曾经有效、现在已过期：失效期间其他进程可能已经接管本机的实体，
    /// watch loop 据此在重新续约前先把全部已激活实体标记 Relocated。
    pub(crate) fn lease_lapsed(&self, now: Instant) -> bool {
        self.primed.load(Ordering::Acquire) && !self.lease.valid(now)
    }

    /// 本次失效的全量回收是否由这次调用发起；已经发起过则返回 false。
    pub(crate) fn begin_lease_teardown(&self) -> bool {
        !self.lease_teardown.swap(true, Ordering::AcqRel)
    }

    /// 冷激活（还没有 slot，因此没有 `verified_epoch` 记忆化）：直接走 HRW。
    pub(crate) fn locate_new(&self, digest: &[u8; 16], now: Instant) -> Locate {
        if !self.clustering_enabled {
            return Locate::Local(0);
        }
        if !self.lease.valid(now) {
            if !self.primed.load(Ordering::Acquire) {
                return Locate::Bootstrapping;
            }
            self.metrics.record_lease_expired();
            return Locate::LeaseExpired;
        }
        let view = self.view();
        if view.is_degraded() {
            return Locate::Degraded;
        }
        view.locate(digest)
    }

    /// 已存在 slot 的判定：先查 `verified_epoch` 记忆化命中，未命中且未
    /// degraded 才算一次 HRW 并回写。命中时只读租约、`view_epoch` 与
    /// `verified_epoch` 三个原子，不取 `view` 读锁。
    pub(crate) fn locate_existing(
        &self,
        digest: &[u8; 16],
        verified_epoch: &AtomicU64,
        now: Instant,
    ) -> Locate {
        if !self.clustering_enabled {
            return Locate::Local(0);
        }
        if !self.lease.valid(now) {
            if !self.primed.load(Ordering::Acquire) {
                return Locate::Bootstrapping;
            }
            self.metrics.record_lease_expired();
            return Locate::LeaseExpired;
        }
        let epoch = self.view_epoch.load(Ordering::Acquire);
        if verified_epoch.load(Ordering::Acquire) == epoch {
            return Locate::Local(epoch);
        }
        let view = self.view();
        if view.is_degraded() {
            return Locate::Degraded;
        }
        let outcome = view.locate(digest);
        if let Locate::Local(epoch) = outcome {
            verified_epoch.store(epoch, Ordering::Release);
        }
        outcome
    }

    /// watch loop 专用：发布新视图（先于租约刷新——旧 `verified_epoch` 从这
    /// 一刻起立即失效）。
    pub(crate) fn publish(&self, next: PlacementView) {
        let epoch = next.epoch();
        self.metrics.set_epoch(epoch);
        self.metrics.set_candidates(next.nodes().len());
        self.metrics.set_degraded(next.is_degraded());
        self.metrics.set_left_at_evicted(next.left_at_evicted());
        if next.hosts_local() {
            self.hosted.store(true, Ordering::Release);
        }
        *self.view.write() = Arc::new(next);
        self.view_epoch.store(epoch, Ordering::Release);
        // watch loop 每个 lease_renew_interval 都会重算并发布；epoch 不变就不唤醒订阅者，业务扫描只跟随真实的视图变化。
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

    /// 当前发布的视图 epoch；出站调用据此判断一次失败前后视图是否变过。
    pub(crate) fn epoch(&self) -> u64 {
        self.view_epoch.load(Ordering::Acquire)
    }

    /// 关闭之后的订阅拿到发送端已不存在的接收端，第一次 `changed()` 即返回 Err。
    pub(crate) fn subscribe_epoch(&self) -> tokio::sync::watch::Receiver<u64> {
        if let Some(sender) = self.epoch_tx.lock().as_ref() {
            return sender.subscribe();
        }
        tokio::sync::watch::channel(self.epoch()).1
    }

    pub(crate) fn close_subscriptions(&self) {
        self.epoch_tx.lock().take();
    }

    /// 冷激活提交点的复核（在 `ResidentTable` 的分片写锁内求值）：判定与插入之
    /// 间的任何一段停顿都可能长过一个 takeover window，三项有一项变了就必须放
    /// 弃。刻意不复用 `locate_new`，避免把复核记成第二次 `lease_expired`。
    pub(crate) fn still_owner(
        &self,
        digest: &[u8; 16],
        epoch: u64,
        generation: u64,
        now: Instant,
    ) -> bool {
        if !self.clustering_enabled {
            return true;
        }
        self.lease.valid(now)
            && self.lease_generation.load(Ordering::Acquire) == generation
            && self.view().locate(digest) == Locate::Local(epoch)
    }
}
