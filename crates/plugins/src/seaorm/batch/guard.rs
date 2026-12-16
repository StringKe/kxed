//! TiDB/MySQL 批量回填与清理守护：单批超限或滑动窗口内慢批达上限时自动降速/熔断，防止共用数据库过载。

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::time::Instant;

/// 保守默认单批硬熔断阈值：单批超过 3 秒立即熔断停止，避免长事务拖垮共用 TiDB。
pub const DEFAULT_MAX_SINGLE_BATCH_DURATION: Duration = Duration::from_secs(3);
/// 保守默认慢批判定阈值：单批超过 800 毫秒记为慢批并触发退避。
pub const DEFAULT_SLOW_BATCH_DURATION: Duration = Duration::from_millis(800);
/// 默认慢批滑动统计窗口：60 秒。
pub const DEFAULT_SLOW_BATCH_WINDOW: Duration = Duration::from_secs(60);
/// 默认滑动窗口内允许的慢批上限：达到 3 批即触发保护熔断。
pub const DEFAULT_SLOW_BATCH_THRESHOLD: usize = 3;
/// 单批变慢但未达到窗口熔断阈值时的默认退避等待时长。
pub const DEFAULT_SOFT_BACKOFF: Duration = Duration::from_millis(250);

/// 回填/清理守护配置（默认值偏保守，适合多业务共用 TiDB 集群）。
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BackfillGuardConfig {
    pub max_single_batch_duration: Duration,
    pub slow_batch_duration: Duration,
    pub slow_batch_window: Duration,
    pub slow_batch_threshold: usize,
    pub soft_backoff: Duration,
}

impl Default for BackfillGuardConfig {
    fn default() -> Self {
        Self {
            max_single_batch_duration: DEFAULT_MAX_SINGLE_BATCH_DURATION,
            slow_batch_duration: DEFAULT_SLOW_BATCH_DURATION,
            slow_batch_window: DEFAULT_SLOW_BATCH_WINDOW,
            slow_batch_threshold: DEFAULT_SLOW_BATCH_THRESHOLD,
            soft_backoff: DEFAULT_SOFT_BACKOFF,
        }
    }
}

impl BackfillGuardConfig {
    #[must_use]
    pub fn with_max_single_batch_duration(mut self, duration: Duration) -> Self {
        self.max_single_batch_duration = duration;
        self
    }

    #[must_use]
    pub fn with_slow_batch_duration(mut self, duration: Duration) -> Self {
        self.slow_batch_duration = duration;
        self
    }

    #[must_use]
    pub fn with_slow_batch_window(mut self, window: Duration) -> Self {
        self.slow_batch_window = window;
        self
    }

    #[must_use]
    pub fn with_slow_batch_threshold(mut self, threshold: usize) -> Self {
        self.slow_batch_threshold = threshold.max(1);
        self
    }

    #[must_use]
    pub fn with_soft_backoff(mut self, backoff: Duration) -> Self {
        self.soft_backoff = backoff;
        self
    }
}

/// 单批执行完毕后由 [`BackfillGuard`] 给出的调度决策。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BackfillGuardDecision {
    Continue,
    SlowDown {
        backoff: Duration,
        elapsed: Duration,
        slow_batches_in_window: usize,
    },
    TripCircuit {
        reason: String,
        elapsed: Duration,
        slow_batches_in_window: usize,
    },
}

/// 回填守护累计运行指标快照。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BackfillGuardMetrics {
    pub total_batches: u64,
    pub total_rows: u64,
    pub max_batch_ms: u64,
    pub total_batch_ms: u64,
    pub slow_batches_in_window: usize,
    pub circuit_tripped: bool,
    pub trip_reason: Option<String>,
}

impl BackfillGuardMetrics {
    pub const fn avg_batch_ms(&self) -> u64 {
        match self.total_batch_ms.checked_div(self.total_batches) {
            Some(v) => v,
            None => 0,
        }
    }
}

/// 批量回填/清理守护：监控每批数据库耗时，单批超限或滑窗慢批达上限时触发降速/熔断。
#[derive(Debug, Clone)]
pub struct BackfillGuard {
    config: BackfillGuardConfig,
    slow_batches: VecDeque<Instant>,
    metrics: BackfillGuardMetrics,
}

impl BackfillGuard {
    pub fn new(config: BackfillGuardConfig) -> Self {
        Self {
            config,
            slow_batches: VecDeque::new(),
            metrics: BackfillGuardMetrics::default(),
        }
    }

    /// 使用默认保守配置构造回填守护。
    pub fn conservative() -> Self {
        Self::new(BackfillGuardConfig::default())
    }

    pub fn is_tripped(&self) -> bool {
        self.metrics.circuit_tripped
    }

    pub fn record_batch(&mut self, elapsed: Duration, rows: usize) -> BackfillGuardDecision {
        self.record_batch_at(Instant::now(), elapsed, rows)
    }

    pub fn record_batch_at(
        &mut self,
        now: Instant,
        elapsed: Duration,
        rows: usize,
    ) -> BackfillGuardDecision {
        self.evict_expired(now);

        let elapsed_ms = u64::try_from(elapsed.as_millis()).unwrap_or(u64::MAX);
        self.metrics.total_batches = self.metrics.total_batches.saturating_add(1);
        self.metrics.total_rows = self.metrics.total_rows.saturating_add(rows as u64);
        self.metrics.max_batch_ms = self.metrics.max_batch_ms.max(elapsed_ms);
        self.metrics.total_batch_ms = self.metrics.total_batch_ms.saturating_add(elapsed_ms);

        if let Some(reason) = self.metrics.trip_reason.clone() {
            self.metrics.slow_batches_in_window = self.slow_batches.len();
            return BackfillGuardDecision::TripCircuit {
                reason,
                elapsed,
                slow_batches_in_window: self.slow_batches.len(),
            };
        }

        if elapsed > self.config.max_single_batch_duration {
            self.slow_batches.push_back(now);
            let slow_count = self.slow_batches.len();
            self.metrics.slow_batches_in_window = slow_count;
            let limit_ms = self.config.max_single_batch_duration.as_millis();
            let reason = format!(
                "回填守护熔断：单批耗时 {elapsed_ms}ms 超过阈值 {limit_ms}ms（批次行数 {rows}）"
            );
            self.metrics.circuit_tripped = true;
            self.metrics.trip_reason = Some(reason.clone());
            return BackfillGuardDecision::TripCircuit {
                reason,
                elapsed,
                slow_batches_in_window: slow_count,
            };
        }

        if elapsed > self.config.slow_batch_duration {
            self.slow_batches.push_back(now);
            let slow_count = self.slow_batches.len();
            self.metrics.slow_batches_in_window = slow_count;
            let threshold = self.config.slow_batch_threshold.max(1);
            if slow_count >= threshold {
                let slow_ms = self.config.slow_batch_duration.as_millis();
                let window_secs = self.config.slow_batch_window.as_secs();
                let reason = format!(
                    "回填守护熔断：{window_secs}s 滑动窗口内已有 {slow_count} 批耗时超过 {slow_ms}ms（最近一批 {elapsed_ms}ms，批次行数 {rows}）"
                );
                self.metrics.circuit_tripped = true;
                self.metrics.trip_reason = Some(reason.clone());
                return BackfillGuardDecision::TripCircuit {
                    reason,
                    elapsed,
                    slow_batches_in_window: slow_count,
                };
            }
            return BackfillGuardDecision::SlowDown {
                backoff: self.config.soft_backoff,
                elapsed,
                slow_batches_in_window: slow_count,
            };
        }

        self.metrics.slow_batches_in_window = self.slow_batches.len();
        BackfillGuardDecision::Continue
    }

    pub fn metrics(&self) -> BackfillGuardMetrics {
        self.metrics.clone()
    }

    fn evict_expired(&mut self, now: Instant) {
        while let Some(&front) = self.slow_batches.front() {
            if now.saturating_duration_since(front) > self.config.slow_batch_window {
                self.slow_batches.pop_front();
            } else {
                break;
            }
        }
    }
}

/// 并发安全的共享回填守护：所有并发工作分片共享同一慢批滑动窗口与粘滞熔断状态。
#[derive(Debug, Clone)]
pub struct SharedBackfillGuard {
    inner: Arc<Mutex<BackfillGuard>>,
}

impl SharedBackfillGuard {
    pub fn new(config: BackfillGuardConfig) -> Self {
        Self {
            inner: Arc::new(Mutex::new(BackfillGuard::new(config))),
        }
    }

    pub fn conservative() -> Self {
        Self::new(BackfillGuardConfig::default())
    }

    pub fn is_tripped(&self) -> bool {
        self.inner
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .is_tripped()
    }

    pub fn metrics(&self) -> BackfillGuardMetrics {
        self.inner
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .metrics()
    }

    pub fn record_batch(&self, elapsed: Duration, rows: usize) -> BackfillGuardDecision {
        self.record_batch_at(Instant::now(), elapsed, rows)
    }

    pub fn record_batch_at(
        &self,
        now: Instant,
        elapsed: Duration,
        rows: usize,
    ) -> BackfillGuardDecision {
        self.inner
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .record_batch_at(now, elapsed, rows)
    }
}
