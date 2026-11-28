use crate::sync::atomic::{AtomicU64, AtomicUsize, Ordering};

/// 上传 handler 的结局：`invalid` 是 handler 成功写入但返回的描述符不合法，`unavailable` 是 handler 声明存储暂时满载或不可用。
#[derive(Clone, Copy)]
pub(super) enum HandlerOutcome {
    Ok,
    Failed,
    Invalid,
    Unavailable,
}

/// 命令与上传的运行计数，宿主经 `LivecellRuntime::metrics_snapshot` 导出。
pub(super) struct RuntimeCounters {
    pub(super) command_busy: AtomicU64,
    pub(super) upload_budget_reject_total: AtomicU64,
    pub(super) upload_in_flight_bytes: AtomicUsize,
    pub(super) upload_in_flight: AtomicUsize,
    upload_handler: [AtomicU64; 4],
    upload_handler_nanos: AtomicU64,
    upload_discard_ok: AtomicU64,
    upload_discard_failed: AtomicU64,
    pub(super) upload_cleanup_fallback: AtomicU64,
    pub(super) retiring_overflow: AtomicU64,
    pub(super) drop_timeouts: AtomicU64,
    pub(super) command_timeouts: AtomicU64,
    pub(super) command_lock_timeouts: AtomicU64,
    pub(super) mount_timeouts: AtomicU64,
    pub(super) navigation_unavailable: AtomicU64,
    pub(super) session_push_lag_total: AtomicU64,
    pub(super) async_load_drop: AtomicU64,
    /// 删除失败按存储故障的速率出现：每个窗口只放行一条 warn，逐次计数由 metrics 承担。
    pub(super) discard_warnings: crate::WarnWindow,
    /// 释放队列溢出与释放超时都随卡住的组件数量增长，与上面同理按窗口合并。
    pub(super) retiring_warnings: crate::WarnWindow,
    pub(super) timeout_warnings: crate::WarnWindow,
    /// 重挂快照回放的逐字段告警随浏览器重发的快照大小增长。
    pub(super) remount_warnings: crate::WarnWindow,
    /// 字段已落地后组件失败的告警随命令速率增长。
    pub(super) component_warnings: crate::WarnWindow,
    /// 存储暂时不可用时每次上传都会失败，告警随上传速率增长。
    pub(super) upload_warnings: crate::WarnWindow,
}

impl Default for RuntimeCounters {
    /// loom 的原子没有 `Default`，计数全部显式从 0 起。
    fn default() -> Self {
        Self {
            command_busy: AtomicU64::new(0),
            upload_budget_reject_total: AtomicU64::new(0),
            upload_in_flight_bytes: AtomicUsize::new(0),
            upload_in_flight: AtomicUsize::new(0),
            upload_handler: [
                AtomicU64::new(0),
                AtomicU64::new(0),
                AtomicU64::new(0),
                AtomicU64::new(0),
            ],
            upload_handler_nanos: AtomicU64::new(0),
            upload_discard_ok: AtomicU64::new(0),
            upload_discard_failed: AtomicU64::new(0),
            upload_cleanup_fallback: AtomicU64::new(0),
            retiring_overflow: AtomicU64::new(0),
            drop_timeouts: AtomicU64::new(0),
            command_timeouts: AtomicU64::new(0),
            command_lock_timeouts: AtomicU64::new(0),
            mount_timeouts: AtomicU64::new(0),
            navigation_unavailable: AtomicU64::new(0),
            session_push_lag_total: AtomicU64::new(0),
            async_load_drop: AtomicU64::new(0),
            discard_warnings: crate::WarnWindow::default(),
            retiring_warnings: crate::WarnWindow::default(),
            timeout_warnings: crate::WarnWindow::default(),
            remount_warnings: crate::WarnWindow::default(),
            component_warnings: crate::WarnWindow::default(),
            upload_warnings: crate::WarnWindow::default(),
        }
    }
}

impl RuntimeCounters {
    pub(super) fn record_handler(&self, outcome: HandlerOutcome, nanos: u64) {
        let index = match outcome {
            HandlerOutcome::Ok => 0,
            HandlerOutcome::Failed => 1,
            HandlerOutcome::Invalid => 2,
            HandlerOutcome::Unavailable => 3,
        };
        self.upload_handler[index].fetch_add(1, Ordering::Relaxed);
        self.upload_handler_nanos
            .fetch_add(nanos, Ordering::Relaxed);
    }

    pub(super) fn record_discard(&self, succeeded: bool) {
        let counter = if succeeded {
            &self.upload_discard_ok
        } else {
            &self.upload_discard_failed
        };
        counter.fetch_add(1, Ordering::Relaxed);
    }

    pub(super) fn fill(&self, stats: &mut super::LivecellMetricsSnapshot) {
        stats.command_busy_reject_total = self.command_busy.load(Ordering::Relaxed);
        stats.upload_budget_reject_total = self.upload_budget_reject_total.load(Ordering::Relaxed);
        stats.upload_in_flight_bytes = self.upload_in_flight_bytes.load(Ordering::Relaxed);
        stats.upload_handler_ok = self.upload_handler[0].load(Ordering::Relaxed);
        stats.upload_handler_failed = self.upload_handler[1].load(Ordering::Relaxed);
        stats.upload_handler_invalid = self.upload_handler[2].load(Ordering::Relaxed);
        stats.upload_handler_unavailable = self.upload_handler[3].load(Ordering::Relaxed);
        stats.upload_handler_nanos_total = self.upload_handler_nanos.load(Ordering::Relaxed);
        stats.upload_discard_ok = self.upload_discard_ok.load(Ordering::Relaxed);
        stats.upload_discard_failed = self.upload_discard_failed.load(Ordering::Relaxed);
        stats.upload_cleanup_fallback_total = self.upload_cleanup_fallback.load(Ordering::Relaxed);
        stats.retiring_overflow_total = self.retiring_overflow.load(Ordering::Relaxed);
        stats.drop_timeout_total = self.drop_timeouts.load(Ordering::Relaxed);
        stats.command_timeout_total = self.command_timeouts.load(Ordering::Relaxed);
        stats.command_lock_timeout_total = self.command_lock_timeouts.load(Ordering::Relaxed);
        stats.mount_timeout_total = self.mount_timeouts.load(Ordering::Relaxed);
        stats.navigation_unavailable_total = self.navigation_unavailable.load(Ordering::Relaxed);
        stats.session_push_lag_total = self.session_push_lag_total.load(Ordering::Relaxed);
        stats.async_load_drop_total = self.async_load_drop.load(Ordering::Relaxed);
    }
}
