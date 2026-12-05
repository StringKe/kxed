//! `kxed_resident_*` 运行期原子计数器与限频日志闸门。

use crate::resident::error::ResidentCallError;
use crate::resident::DeactivateReason;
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
pub(crate) use render::{write_counter, write_gauge, write_single_labeled};
pub use snapshot::ResidentMetricsSnapshot;

/// `activate` 回调的五种结局分类；`Interrupted` 表示回调返回前收到让出、关停信号或租约过期。
#[derive(Clone, Copy)]
pub(crate) enum ActivateOutcome {
    Ok,
    Business,
    Panic,
    Timeout,
    Interrupted,
}

/// 冷激活准入拒绝原因分类。
#[derive(Clone, Copy)]
pub(crate) enum ActivateRejectReason {
    Capacity,
    Degraded,
    /// 提交点复核时发现视图 epoch、租约代次或租约有效性已变化，本机失去该 key 归属。
    Stale,
    /// 进程已进入 `begin_drain`，停止接纳新的冷激活。
    Draining,
    /// 本地放置租约已过期。
    LeaseExpired,
}

/// 客户端调用的最终结局分类，与返回给调用方的 [`ResidentCallError`] 一一对应。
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

/// 归属节点上消息处理回调的触发来源。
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

/// 本地实体邮箱拒绝入队的原因。
#[derive(Clone, Copy)]
pub(crate) enum MailboxRejectReason {
    Full,
    Closed,
    Bytes,
    RemoteCalls,
}

/// 跨节点单向通知在接收端丢弃的原因分类。
#[doc(hidden)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NotifyDropReason {
    Relocated,
    Unavailable,
    Codec,
    Unregistered,
    Mailbox,
    ForwardFailed,
    /// 后台通知任务并发上限或本地冷激活容量预算耗尽。
    Capacity,
    /// 放置视图在有界等待窗口内未完成首次就绪。
    Bootstrapping,
}

/// 入站释放握手请求的四种应答结局。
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
    deactivate: [AtomicU64; 6],
    deactivate_force: AtomicU64,
    deactivate_panic: AtomicU64,
    call: [AtomicU64; 15],
    handle: [[AtomicU64; 6]; 2],
    mailbox_reject: [AtomicU64; 4],
    mailbox_drop: AtomicU64,
    notify_forward: AtomicU64,
    notify_drop: [AtomicU64; 8],
    supersede: AtomicU64,
    redirect: AtomicU64,
    release: [AtomicU64; 4],
    call_from_event: AtomicU64,
    call_retry: AtomicU64,
    call_abandon: AtomicU64,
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

    /// 归属节点异常日志限频准入；允许输出时返回本窗口内已折叠的同类日志条数。
    pub(crate) fn admit_owner_log(&self, name: &'static str, event: OwnerLog) -> Option<u64> {
        self.owner_log.admit(name, event, Instant::now())
    }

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

    pub fn record_deactivate_force(&self) {
        self.deactivate_force.fetch_add(1, Ordering::Relaxed);
    }

    pub fn record_deactivate_panic(&self) {
        self.deactivate_panic.fetch_add(1, Ordering::Relaxed);
    }

    /// 因超时强制取消或发生 panic 的 `deactivate` 累计次数。
    pub(crate) fn deactivate_unfinished(&self) -> u64 {
        self.deactivate_force.load(Ordering::Relaxed)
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

    pub fn record_mailbox_drop(&self) {
        self.mailbox_drop.fetch_add(1, Ordering::Relaxed);
    }

    pub fn record_notify_forward(&self) {
        self.notify_forward.fetch_add(1, Ordering::Relaxed);
    }

    pub fn record_notify_drop(&self, reason: NotifyDropReason) {
        self.notify_drop[render::notify_drop_index(reason)].fetch_add(1, Ordering::Relaxed);
    }

    pub fn record_supersede(&self) {
        self.supersede.fetch_add(1, Ordering::Relaxed);
    }

    pub fn record_redirect(&self) {
        self.redirect.fetch_add(1, Ordering::Relaxed);
    }

    /// 记录在事件广播订阅回调内发起的 Resident 调用次数，供观测扇出放大效应。
    pub fn record_call_from_event(&self) {
        self.call_from_event.fetch_add(1, Ordering::Relaxed);
    }

    pub fn record_call_retry(&self) {
        self.call_retry.fetch_add(1, Ordering::Relaxed);
    }

    pub fn record_call_abandon(&self) {
        self.call_abandon.fetch_add(1, Ordering::Relaxed);
    }

    pub(crate) fn start_tick(&self) -> PhaseTimer<'_> {
        self.tick_clock.start()
    }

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
