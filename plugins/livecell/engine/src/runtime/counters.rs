use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};

/// 上传 handler 的结局：`invalid` 是 handler 成功写入但返回的描述符不合法。
#[derive(Clone, Copy)]
pub(super) enum HandlerOutcome {
    Ok,
    Failed,
    Invalid,
}

/// 命令与上传的运行计数，宿主经 `LivecellRuntime::stats` 导出。
#[derive(Default)]
pub(super) struct RuntimeCounters {
    pub(super) command_busy: AtomicU64,
    pub(super) upload_budget_rejected: AtomicU64,
    pub(super) upload_inflight_bytes: AtomicUsize,
    upload_handler: [AtomicU64; 3],
    upload_handler_micros: AtomicU64,
    upload_discard_ok: AtomicU64,
    upload_discard_failed: AtomicU64,
    pub(super) upload_cleanup_fallback: AtomicU64,
    pub(super) retiring_overflow: AtomicU64,
    pub(super) drop_timeouts: AtomicU64,
    pub(super) command_timeouts: AtomicU64,
    pub(super) command_lock_timeouts: AtomicU64,
    pub(super) mount_timeouts: AtomicU64,
    pub(super) navigation_unavailable: AtomicU64,
    /// 删除失败按存储故障的速率出现：每个窗口只放行一条 warn，逐次计数由 metrics 承担。
    pub(super) discard_warnings: crate::WarnWindow,
    /// 释放队列溢出与释放超时都随卡住的组件数量增长，与上面同理按窗口合并。
    pub(super) retiring_warnings: crate::WarnWindow,
    pub(super) timeout_warnings: crate::WarnWindow,
    /// 重挂快照回放的逐字段告警随浏览器重发的快照大小增长。
    pub(super) remount_warnings: crate::WarnWindow,
}

impl RuntimeCounters {
    pub(super) fn record_handler(&self, outcome: HandlerOutcome, micros: u64) {
        let index = match outcome {
            HandlerOutcome::Ok => 0,
            HandlerOutcome::Failed => 1,
            HandlerOutcome::Invalid => 2,
        };
        self.upload_handler[index].fetch_add(1, Ordering::Relaxed);
        self.upload_handler_micros
            .fetch_add(micros, Ordering::Relaxed);
    }

    pub(super) fn record_discard(&self, succeeded: bool) {
        let counter = if succeeded {
            &self.upload_discard_ok
        } else {
            &self.upload_discard_failed
        };
        counter.fetch_add(1, Ordering::Relaxed);
    }

    pub(super) fn fill(&self, stats: &mut super::LivecellStats) {
        stats.command_busy_rejected = self.command_busy.load(Ordering::Relaxed);
        stats.upload_budget_rejected = self.upload_budget_rejected.load(Ordering::Relaxed);
        stats.upload_inflight_bytes = self.upload_inflight_bytes.load(Ordering::Relaxed);
        stats.upload_handler_ok = self.upload_handler[0].load(Ordering::Relaxed);
        stats.upload_handler_failed = self.upload_handler[1].load(Ordering::Relaxed);
        stats.upload_handler_invalid = self.upload_handler[2].load(Ordering::Relaxed);
        stats.upload_handler_micros = self.upload_handler_micros.load(Ordering::Relaxed);
        stats.upload_discard_ok = self.upload_discard_ok.load(Ordering::Relaxed);
        stats.upload_discard_failed = self.upload_discard_failed.load(Ordering::Relaxed);
        stats.upload_cleanup_fallback = self.upload_cleanup_fallback.load(Ordering::Relaxed);
        stats.retiring_overflow = self.retiring_overflow.load(Ordering::Relaxed);
        stats.drop_timeouts = self.drop_timeouts.load(Ordering::Relaxed);
        stats.command_timeouts = self.command_timeouts.load(Ordering::Relaxed);
        stats.command_lock_timeouts = self.command_lock_timeouts.load(Ordering::Relaxed);
        stats.mount_timeouts = self.mount_timeouts.load(Ordering::Relaxed);
        stats.navigation_unavailable = self.navigation_unavailable.load(Ordering::Relaxed);
    }
}
