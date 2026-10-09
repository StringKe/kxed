//! `kxed_resident_*` 计数器；`redirect_total` 与 `release_total` 是跨节点
//! phase（wire 路由）在这里获得的第一个真实自增点。

use crate::error::ResidentCallError;
use crate::DeactivateReason;
use std::sync::atomic::{AtomicU64, Ordering};
use tokio::time::Instant;

mod clock;
mod help;
mod log_gate;
mod render;
mod snapshot;

use clock::{PhaseClock, PhaseTimer};
pub(crate) use help::write_header;
use log_gate::LogGate;
pub(crate) use log_gate::OwnerLog;
pub use snapshot::ResidentMetricsSnapshot;

/// activate 的五条真实出口。`Interrupted` 是「还没返回就收到让出、关停或租约失效」，与
/// `Timeout` 分开：超时说明业务回调自己卡住，中断说明归属或进程先走了。
#[derive(Clone, Copy)]
pub(crate) enum ActivateOutcome {
    Ok,
    Business,
    Panic,
    Timeout,
    Interrupted,
}

/// 冷激活准入被拒绝的原因；`not_registered`（wire 分发校验）与
/// `claim_timeout`（接管门控）留到各自的 slice 再补真实自增点。
#[derive(Clone, Copy)]
pub(crate) enum ActivateRejectReason {
    Capacity,
    Degraded,
    /// 冷激活的提交点复核失败：判定与插入之间视图 epoch、租约代次或租约有效性
    /// 变了，本机已经不再是这个 key 的 owner。
    Stale,
    /// 进程已 `begin_drain`，不再接纳新实体。
    Draining,
    /// 本机租约已失效，无法证明自己仍是 owner。
    LeaseExpired,
}

/// `ResidentRef::call_until` 的唯一出口，按最终返回值分支记录，metrics 与
/// 调用方看到的错误分类是同一份判定，不会出现"指标说 ok 但调用方看到错误"。
#[derive(Clone, Copy)]
pub(crate) enum CallOutcome {
    Ok,
    Business,
    Activate,
    Unavailable,
    Busy,
    Timeout,
    TooLarge,
    Codec,
    Superseded,
    Closed,
    Panic,
    NotRegistered,
    Interrupted,
    ReplyUndeliverable,
    InvalidId,
}

impl CallOutcome {
    /// `ResidentRef::call_until` 的唯一分类点：指标与调用方看到的错误出自同一
    /// 个返回值，不会出现「指标说 ok 但调用方拿到错误」。
    pub(crate) fn of<T, E>(result: &Result<T, ResidentCallError<E>>) -> Self {
        match result {
            Ok(_) => Self::Ok,
            Err(ResidentCallError::Business(_)) => Self::Business,
            Err(ResidentCallError::Activate(_)) => Self::Activate,
            Err(ResidentCallError::Unavailable) => Self::Unavailable,
            Err(ResidentCallError::Busy) => Self::Busy,
            Err(ResidentCallError::Superseded) => Self::Superseded,
            Err(ResidentCallError::Timeout) => Self::Timeout,
            Err(ResidentCallError::Interrupted) => Self::Interrupted,
            Err(ResidentCallError::TooLarge) => Self::TooLarge,
            Err(ResidentCallError::Codec) => Self::Codec,
            Err(ResidentCallError::ReplyUndeliverable) => Self::ReplyUndeliverable,
            Err(ResidentCallError::NotRegistered) => Self::NotRegistered,
            Err(ResidentCallError::Closed) => Self::Closed,
            Err(ResidentCallError::Panic) => Self::Panic,
            Err(ResidentCallError::InvalidId(_)) => Self::InvalidId,
        }
    }
}

/// `call_total` 记在调用方进程，notify 没有调用方；handler 的结局只有执行它的 owner
/// 进程看得到，按来源分开计数。
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum HandleSource {
    Call,
    Notify,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum HandleOutcome {
    Ok,
    Business,
    Timeout,
    Panic,
    TooLarge,
    Codec,
}

/// 邮箱投递失败的真实原因：单实体深度满、actor 已经退出、进程级邮箱字节预算耗尽，
/// 或同一实体的远端在途 call 已达上限。
#[derive(Clone, Copy)]
pub(crate) enum MailboxRejectReason {
    Full,
    Closed,
    Bytes,
    RemoteCalls,
}

/// 跨节点 notify 在接收侧被丢弃的原因；`Relocated` 是「已转发一跳仍不是 owner」。
/// `pub` 只为满足 `NotifyOutcome` 的可见性约束，非业务 API。
#[doc(hidden)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NotifyDropReason {
    Relocated,
    Unavailable,
    Codec,
    Unregistered,
    Mailbox,
    ForwardFailed,
    /// 本机容量拒绝：notify 派生任务预算已满，或冷激活时实例、id 字节、握手占位已满。
    /// `dispatch_notify` spawn 之后立刻归还传输层 credit，没有这条计数，无界
    /// spawn 与正常转发在指标上完全一样。
    Capacity,
    /// 放置视图还没算过第一次，等满有界窗口后仍无法判定归属。与
    /// `Unavailable`（已知没有可用 owner）分开计数，否则运维分不清
    /// 「集群还没准备好」和「确实没有 owner」。
    Bootstrapping,
}

/// `service/inbound/release.rs::accept_release` 的唯一出口，四选一（docs/RESIDENT.md 第 6 节）。
#[derive(Clone, Copy)]
pub(crate) enum ReleaseOutcome {
    Released,
    Retained,
    Absent,
    Busy,
}

#[derive(Default)]
pub(crate) struct ResidentMetrics {
    activate: [AtomicU64; 5],
    activate_reject: [AtomicU64; 5],
    deactivate: [AtomicU64; 5],
    deactivate_forced: AtomicU64,
    deactivate_panic: AtomicU64,
    call: [AtomicU64; 15],
    handle: [[AtomicU64; 6]; 2],
    mailbox_reject: [AtomicU64; 4],
    mailbox_dropped: AtomicU64,
    notify_forwarded: AtomicU64,
    notify_dropped: [AtomicU64; 8],
    superseded: AtomicU64,
    redirect: AtomicU64,
    release: [AtomicU64; 4],
    call_from_event: AtomicU64,
    call_retried: AtomicU64,
    call_abandoned: AtomicU64,
    tick: AtomicU64,
    tick_error: AtomicU64,
    tick_clock: PhaseClock,
    activate_clock: PhaseClock,
    handle_clock: [PhaseClock; 2],
    deactivate_clock: PhaseClock,
    owner_log: LogGate,
}

impl ResidentMetrics {
    pub fn record_activate(&self, outcome: ActivateOutcome) {
        self.activate[render::activate_index(outcome)].fetch_add(1, Ordering::Relaxed);
    }

    pub fn record_activate_reject(&self, reason: ActivateRejectReason) {
        self.activate_reject[render::activate_reject_index(reason)].fetch_add(1, Ordering::Relaxed);
    }

    /// owner 侧日志的限频闸门：故障实体每次调用都会重新激活或再次失败，逐次落日志会淹没
    /// 日志管道；结局计数仍逐次精确。放行时返回被压下的条数。
    pub(crate) fn admit_owner_log(&self, name: &'static str, event: OwnerLog) -> Option<u64> {
        self.owner_log.admit(name, event, Instant::now())
    }

    /// 慢但成功的回调不出现在任何结局计数里，只能从在途数与累计耗时上看出来。
    pub(crate) fn start_activate(&self) -> PhaseTimer<'_> {
        self.activate_clock.start()
    }

    pub(crate) fn start_handle(&self, source: HandleSource) -> PhaseTimer<'_> {
        self.handle_clock[render::handle_source_index(source)].start()
    }

    pub(crate) fn start_deactivate(&self) -> PhaseTimer<'_> {
        self.deactivate_clock.start()
    }

    pub fn record_deactivate(&self, reason: DeactivateReason) {
        self.deactivate[render::deactivate_index(reason)].fetch_add(1, Ordering::Relaxed);
    }

    pub fn record_deactivate_forced(&self) {
        self.deactivate_forced.fetch_add(1, Ordering::Relaxed);
    }

    /// `deactivate` 里 panic 掉的收尾没有任何调用方能观察到：调用方早就拿到了
    /// 结果，`record_deactivate` 照样按正常原因计数。没有这个计数，状态没落盘
    /// 与落盘成功在指标上完全一样。
    pub fn record_deactivate_panic(&self) {
        self.deactivate_panic.fetch_add(1, Ordering::Relaxed);
    }

    /// 被 `deactivate_timeout` 取消或 panic 的收尾总数，状态都可能没落盘。
    pub(crate) fn deactivate_unfinished(&self) -> u64 {
        self.deactivate_forced.load(Ordering::Relaxed)
            + self.deactivate_panic.load(Ordering::Relaxed)
    }

    pub fn record_call(&self, outcome: CallOutcome) {
        self.call[render::call_index(outcome)].fetch_add(1, Ordering::Relaxed);
    }

    pub fn record_handle(&self, source: HandleSource, outcome: HandleOutcome) {
        self.handle[render::handle_source_index(source)][render::handle_outcome_index(outcome)]
            .fetch_add(1, Ordering::Relaxed);
    }

    pub fn record_mailbox_reject(&self, reason: MailboxRejectReason) {
        self.mailbox_reject[render::mailbox_reject_index(reason)].fetch_add(1, Ordering::Relaxed);
    }

    pub fn record_mailbox_dropped(&self) {
        self.mailbox_dropped.fetch_add(1, Ordering::Relaxed);
    }

    pub fn record_notify_forwarded(&self) {
        self.notify_forwarded.fetch_add(1, Ordering::Relaxed);
    }

    /// 接收侧无法把一条 notify 交给本机 actor 时的唯一自增点：notify 是
    /// at-most-once，这里是它「丢了」的全部可观测证据。
    pub fn record_notify_dropped(&self, reason: NotifyDropReason) {
        self.notify_dropped[render::notify_drop_index(reason)].fetch_add(1, Ordering::Relaxed);
    }

    pub fn record_superseded(&self) {
        self.superseded.fetch_add(1, Ordering::Relaxed);
    }

    /// `ResidentRef::call` 收到 `NotOwner` 或发送前拒绝、且选路后视图已变而重新 `route` 时的唯一自增点；
    /// 视图未变与背压走退避重试，`Timeout` 与到达重定向上限同样不会走到这里。
    pub fn record_redirect(&self) {
        self.redirect.fetch_add(1, Ordering::Relaxed);
    }

    /// `#[on]` handler 在每个进程各执行一次，从中调用 `ResidentRef` 会按进程
    /// 数放大。框架不拦（只读 call 在每个进程刷新本地缓存是合法用法），但放大
    /// 必须可见，否则业务只能在生产事故里发现它。
    pub fn record_call_from_event(&self) {
        self.call_from_event.fetch_add(1, Ordering::Relaxed);
    }

    /// `ResidentRef` 在 `Unavailable` / `Busy` 上自动重试一次的自增点：重试是
    /// 框架行为，调用方看不见，没有这个计数就无法把「放置面抖动」与「调用面
    /// 稳定」区分开。
    pub fn record_call_retried(&self) {
        self.call_retried.fetch_add(1, Ordering::Relaxed);
    }

    /// 出队时调用方已放弃等待、因此没有交给 handler 的 Call；它与 `call_total{outcome="timeout"}`
    /// 的差值说明超时发生在排队而不是执行里。
    pub fn record_call_abandoned(&self) {
        self.call_abandoned.fetch_add(1, Ordering::Relaxed);
    }

    /// tick 期间 actor 不处理邮箱也不做空闲回收，卡住的 tick 只能从在途数与累计耗时上看出来。
    pub(crate) fn start_tick(&self) -> PhaseTimer<'_> {
        self.tick_clock.start()
    }

    /// 每次 `Resident::tick` 真正被调用时自增；`tick_error` 只在业务返回 `Err`
    /// 或 handler panic 时额外自增，两者都不会停用实体。
    pub fn record_tick(&self, failed: bool) {
        self.tick.fetch_add(1, Ordering::Relaxed);
        if failed {
            self.tick_error.fetch_add(1, Ordering::Relaxed);
        }
    }

    pub fn record_release(&self, outcome: ReleaseOutcome) {
        self.release[render::release_index(outcome)].fetch_add(1, Ordering::Relaxed);
    }
}
