use super::LivecellRuntime;
use std::sync::atomic::Ordering;

/// 进程内 Livecell 容量的只读快照，宿主据此导出 gauge 与 counter。每 page 的 processed 环在 page 锁内，逐页等锁会阻塞采集，所以只给全局回放环的字节。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct LivecellMetricsSnapshot {
    pub pages: usize,
    pub sessions: usize,
    pub retired_replay_bytes: usize,
    pub remount_replay_bytes: usize,
    /// `max_pages` 满载时被拒绝的 mount 累计次数。
    pub mount_capacity_reject_total: u64,
    /// 已摘除、等待周期 sweep 或 shutdown 执行 `drop_component` 的组件数。
    pub retiring_components: usize,
    /// page 或 session 的命令队列、宿主 task group 满载时回 Busy 的命令累计次数。
    pub command_busy_reject_total: u64,
    /// 上传字节预算不足、读 body 之前被拒的上传累计次数。
    pub upload_budget_reject_total: u64,
    pub upload_in_flight_bytes: usize,
    pub upload_handler_ok: u64,
    pub upload_handler_failed: u64,
    pub upload_handler_invalid: u64,
    /// handler 以 `LiveError::unavailable` 结束、按可重试 503 拒绝的次数。
    pub upload_handler_unavailable: u64,
    /// 上传 handler 累计耗时（纳秒），除以四种结局之和即平均耗时。
    pub upload_handler_nanos_total: u64,
    pub upload_discard_ok: u64,
    pub upload_discard_failed: u64,
    /// 清理任务没能登记进宿主 task group、改为直接 spawn 的次数。
    pub upload_cleanup_fallback_total: u64,
    /// 释放队列已满、组件被直接放弃（未执行 `drop_component`）的累计次数。
    pub retiring_overflow_total: u64,
    /// `drop_component` 超过 `drop_timeout` 被放弃的累计次数。
    pub drop_timeout_total: u64,
    /// 命令或只读 query 超过 `command_timeout`、page 被摘除的累计次数。
    pub command_timeout_total: u64,
    /// 排队命令、WS connect、上传凭据校验与重挂后摘除被替换页等页锁超过 `command_timeout` 的累计次数；前三者回 Busy，page 都不因此摘除。
    pub command_lock_timeout_total: u64,
    /// 组件 mount 超过 `command_timeout` 的累计次数。
    pub mount_timeout_total: u64,
    /// 导航授权后端不可用、按可重试 Busy 拒绝的累计次数。
    pub navigation_unavailable_total: u64,
    /// session 推送字节预算已满、推送改发落后标记的累计次数。
    pub session_push_lag_total: u64,
    /// `MountCtx::load_async` 的结果没能交给 `info` 的累计条数：输出序列化失败、future panic 或页面授权复查暂时失败。
    pub async_load_drop_total: u64,
    /// 进程已进入集群而 UploadHandler 没有声明 `UploadLocality::Shared`。
    pub upload_store_degraded: bool,
}

impl LivecellRuntime {
    pub fn metrics_snapshot(&self) -> LivecellMetricsSnapshot {
        let mut snapshot = LivecellMetricsSnapshot {
            pages: self
                .inner
                .pages
                .read()
                .unwrap_or_else(|e| e.into_inner())
                .len(),
            sessions: self
                .inner
                .sessions
                .read()
                .unwrap_or_else(|e| e.into_inner())
                .len(),
            retired_replay_bytes: self
                .inner
                .retired
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .bytes(),
            remount_replay_bytes: self
                .inner
                .remounts
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .bytes(),
            mount_capacity_reject_total: self
                .inner
                .mount_capacity_reject_total
                .load(Ordering::Relaxed),
            retiring_components: self.inner.retiring_len(),
            upload_store_degraded: self.inner.upload_store_degraded.load(Ordering::Acquire),
            ..LivecellMetricsSnapshot::default()
        };
        self.inner.counters.fill(&mut snapshot);
        snapshot
    }

    /// 宿主的上传清理没能登记进 task group 时计一次，退化路径因此可观测。
    #[doc(hidden)]
    pub fn record_upload_cleanup_fallback(&self) {
        self.inner
            .counters
            .upload_cleanup_fallback
            .fetch_add(1, Ordering::Relaxed);
    }

    /// 宿主的 task group 满额或已停止接纳、命令在执行前回 Busy 时计一次，与 page、session 队列满载同一指标。
    #[doc(hidden)]
    pub fn record_command_busy(&self) {
        self.inner
            .counters
            .command_busy
            .fetch_add(1, Ordering::Relaxed);
    }
}
