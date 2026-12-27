//! 本地磁盘 Spool 持久化缓冲：支持 group-commit JSONL 与 SQLite 专用写线程缓冲，
//! 并内置按积压水位驱动的 Live / Backfill 双速投递切换。

mod consumer;
#[cfg(test)]
mod consumer_tests;
mod jsonl;
#[cfg(test)]
mod jsonl_tests;
mod jsonl_writer;
mod pipeline;
#[cfg(feature = "seaorm-sqlite")]
mod sqlite;
#[cfg(test)]
mod tests;

pub use jsonl::{JsonlDiskSpool, JsonlRecoveryReport};
pub use pipeline::DiskSpoolPipeline;
#[cfg(feature = "seaorm-sqlite")]
pub use sqlite::SqliteDiskSpool;

use std::path::PathBuf;
use std::time::Duration;

/// 投递速率模式：低积压走低延迟 `Live`，高积压自动切大批量 `Backfill`。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum BatchDeliveryMode {
    #[default]
    Live,
    Backfill,
}

/// 本地磁盘 Spool 存储实现形态。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum DiskSpoolMode {
    /// 专用写协程将短窗口内到达的记录合并写入 `.jsonl` 并一次 `sync_data` 落盘，轮换后全销自动删文件。
    #[default]
    Jsonl,
    /// 基于 SQLite WAL 模式的专用单写线程表缓冲（需启用 `seaorm-sqlite`）。
    Sqlite,
}

/// 存储在本地 Spool 中的单条持久化记录。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DiskSpoolRecord {
    pub seq: u64,
    pub payload: String,
    pub payload_bytes: usize,
}

/// 本地 Spool 运行时统计快照。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DiskSpoolMetricsSnapshot {
    pub pending_items: u64,
    pub pending_bytes: u64,
    pub corrupted_lines: u64,
    pub mode: BatchDeliveryMode,
}

/// 本地磁盘 Spool 管道配置项。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DiskSpoolOptions {
    pub dir: PathBuf,
    pub mode: DiskSpoolMode,
    pub group_commit_window: Duration,
    pub max_group_items: usize,
    pub rotate_interval: Duration,
    pub backfill_threshold_items: usize,
    pub live_batch_items: usize,
    pub live_batch_bytes: usize,
    pub live_interval: Duration,
    pub backfill_batch_items: usize,
    pub backfill_batch_bytes: usize,
    pub backfill_interval: Duration,
}

impl DiskSpoolOptions {
    pub fn new(dir: impl Into<PathBuf>) -> Self {
        Self {
            dir: dir.into(),
            mode: DiskSpoolMode::Jsonl,
            group_commit_window: Duration::from_millis(5),
            max_group_items: 1_000,
            rotate_interval: Duration::from_secs(60),
            backfill_threshold_items: 10_000,
            live_batch_items: 500,
            live_batch_bytes: 1024 * 1024,
            live_interval: Duration::from_millis(200),
            backfill_batch_items: 2_000,
            backfill_batch_bytes: 4 * 1024 * 1024,
            backfill_interval: Duration::from_millis(20),
        }
    }

    #[must_use]
    pub fn with_mode(mut self, mode: DiskSpoolMode) -> Self {
        self.mode = mode;
        self
    }

    #[must_use]
    pub fn with_group_commit_window(mut self, window: Duration) -> Self {
        self.group_commit_window = window.max(Duration::from_millis(1));
        self
    }

    #[must_use]
    pub fn with_max_group_items(mut self, max_items: usize) -> Self {
        self.max_group_items = max_items.max(1);
        self
    }

    #[must_use]
    pub fn with_rotate_interval(mut self, interval: Duration) -> Self {
        self.rotate_interval = interval.max(Duration::from_millis(10));
        self
    }

    #[must_use]
    pub fn with_backfill_threshold_items(mut self, threshold: usize) -> Self {
        self.backfill_threshold_items = threshold.max(1);
        self
    }

    #[must_use]
    pub fn with_live_pace(
        mut self,
        batch_items: usize,
        batch_bytes: usize,
        interval: Duration,
    ) -> Self {
        self.live_batch_items = batch_items.max(1);
        self.live_batch_bytes = batch_bytes.max(64);
        self.live_interval = interval.max(Duration::from_millis(1));
        self
    }

    #[must_use]
    pub fn with_backfill_pace(
        mut self,
        batch_items: usize,
        batch_bytes: usize,
        interval: Duration,
    ) -> Self {
        self.backfill_batch_items = batch_items.max(1);
        self.backfill_batch_bytes = batch_bytes.max(64);
        self.backfill_interval = interval.max(Duration::from_millis(1));
        self
    }

    pub fn delivery_mode_for(&self, pending_items: u64) -> BatchDeliveryMode {
        if pending_items > self.backfill_threshold_items as u64 {
            BatchDeliveryMode::Backfill
        } else {
            BatchDeliveryMode::Live
        }
    }

    pub fn batch_limits(&self, mode: BatchDeliveryMode) -> (usize, usize, Duration) {
        match mode {
            BatchDeliveryMode::Live => (
                self.live_batch_items,
                self.live_batch_bytes,
                self.live_interval,
            ),
            BatchDeliveryMode::Backfill => (
                self.backfill_batch_items,
                self.backfill_batch_bytes,
                self.backfill_interval,
            ),
        }
    }
}
