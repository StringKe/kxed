//! SeaORM 分批写入、分片查询、限速批量清理与慢批熔断守护（默认值面向多服务共用 TiDB 保守设计）。

mod guard;
#[cfg(test)]
mod tests;

pub use guard::{
    BackfillGuard, BackfillGuardConfig, BackfillGuardDecision, BackfillGuardMetrics,
    SharedBackfillGuard, DEFAULT_MAX_SINGLE_BATCH_DURATION, DEFAULT_SLOW_BATCH_DURATION,
    DEFAULT_SLOW_BATCH_THRESHOLD, DEFAULT_SLOW_BATCH_WINDOW, DEFAULT_SOFT_BACKOFF,
};

use sea_orm::{ActiveModelTrait, ConnectionTrait, DbErr, EntityTrait};
use std::future::Future;
use std::time::Duration;
use tokio::time::{sleep, Instant};

/// 保守默认分批插入大小：每条 multi-row INSERT 至多 200 行，避免 TiDB 单事务过大或参数超限。
pub const DEFAULT_INSERT_CHUNK_SIZE: usize = 200;
/// 保守默认 `IN (...)` 分片查询键数：单批至多 500 个键，避免计划膨胀与长 SQL 解析开销。
pub const DEFAULT_QUERY_IN_CHUNK_SIZE: usize = 500;
/// 保守默认单批清理行数上限：每批至多 500 行，避免 TiDB 锁冲突与 GC 抖动。
pub const DEFAULT_PRUNE_BATCH_SIZE: u64 = 500;
/// 保守默认清理批间让渡停顿：每批间隔 50ms 保护在线业务流量。
pub const DEFAULT_PRUNE_PAUSE: Duration = Duration::from_millis(50);

/// 分批插入 ActiveModel 集合，返回累计插入行数；空集合不发 SQL，兼容 SQLite / PostgreSQL / MySQL / TiDB。
pub async fn insert_many_chunked<A, C, I>(
    db: &C,
    models: I,
    chunk_size: usize,
) -> Result<u64, DbErr>
where
    A: ActiveModelTrait,
    C: ConnectionTrait,
    I: IntoIterator<Item = A>,
{
    if chunk_size == 0 {
        return Err(DbErr::Custom(
            "insert_many_chunked requires chunk_size >= 1".to_owned(),
        ));
    }
    let mut iter = models.into_iter().peekable();
    let mut inserted = 0_u64;
    let mut chunk = Vec::with_capacity(chunk_size.min(DEFAULT_INSERT_CHUNK_SIZE * 4));
    while iter.peek().is_some() {
        chunk.clear();
        for _ in 0..chunk_size {
            match iter.next() {
                Some(model) => chunk.push(model),
                None => break,
            }
        }
        let batch_len = chunk.len() as u64;
        if batch_len == 0 {
            break;
        }
        <A::Entity as EntityTrait>::insert_many(chunk.drain(..))
            .exec_without_returning(db)
            .await?;
        inserted = inserted.saturating_add(batch_len);
    }
    Ok(inserted)
}

/// 将大键集合按 `chunk_size` 切片后逐批执行查询并合并结果；空切片直接返回空 `Vec`。
pub async fn query_in_chunks<K, T, F, Fut>(
    keys: &[K],
    chunk_size: usize,
    mut fetch: F,
) -> Result<Vec<T>, DbErr>
where
    F: FnMut(&[K]) -> Fut,
    Fut: Future<Output = Result<Vec<T>, DbErr>>,
{
    if chunk_size == 0 {
        return Err(DbErr::Custom(
            "query_in_chunks requires chunk_size >= 1".to_owned(),
        ));
    }
    if keys.is_empty() {
        return Ok(Vec::new());
    }
    let mut out = Vec::new();
    for chunk in keys.chunks(chunk_size) {
        let rows = fetch(chunk).await?;
        out.extend(rows);
    }
    Ok(out)
}

/// [`prune_in_batches`] 运行选项（默认保守参数并自带 [`BackfillGuardConfig`] 保护）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PruneOptions {
    /// 单批最大删除行数，默认 [`DEFAULT_PRUNE_BATCH_SIZE`]（500）。
    pub batch_size: u64,
    /// 可选单轮最大批次数上限（防 Cron 任务超时跑满）。
    pub max_batches: Option<u64>,
    /// 批次间的常规让渡停顿，默认 [`DEFAULT_PRUNE_PAUSE`]（50ms）。
    pub pause_between_batches: Duration,
    /// 可选慢批熔断守护配置，默认开启保守配置以保护共用 TiDB。
    pub guard: Option<BackfillGuardConfig>,
}

impl Default for PruneOptions {
    fn default() -> Self {
        Self {
            batch_size: DEFAULT_PRUNE_BATCH_SIZE,
            max_batches: None,
            pause_between_batches: DEFAULT_PRUNE_PAUSE,
            guard: Some(BackfillGuardConfig::default()),
        }
    }
}

impl PruneOptions {
    #[must_use]
    pub fn with_batch_size(mut self, batch_size: u64) -> Self {
        self.batch_size = batch_size;
        self
    }

    #[must_use]
    pub fn with_max_batches(mut self, max_batches: u64) -> Self {
        self.max_batches = Some(max_batches);
        self
    }

    #[must_use]
    pub fn with_pause(mut self, pause: Duration) -> Self {
        self.pause_between_batches = pause;
        self
    }

    #[must_use]
    pub fn with_guard(mut self, guard: Option<BackfillGuardConfig>) -> Self {
        self.guard = guard;
        self
    }
}

/// [`prune_in_batches`] 批量清理执行摘要。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PruneReport {
    pub deleted_rows: u64,
    pub batches: u64,
    pub stopped_by_limit: bool,
    pub tripped_reason: Option<String>,
}

/// 循环按批执行清理回调 `delete_batch(batch_size) -> deleted_rows`，
/// 自动在删除不足 `batch_size` 时结束，并在配置 `guard` 时对慢批降速或在超限时熔断。
pub async fn prune_in_batches<F, Fut>(
    options: PruneOptions,
    mut delete_batch: F,
) -> Result<PruneReport, DbErr>
where
    F: FnMut(u64) -> Fut,
    Fut: Future<Output = Result<u64, DbErr>>,
{
    if options.batch_size == 0 {
        return Err(DbErr::Custom(
            "prune_in_batches requires batch_size >= 1".to_owned(),
        ));
    }
    let mut guard = options.guard.map(BackfillGuard::new);
    let mut report = PruneReport::default();
    loop {
        if let Some(limit) = options.max_batches {
            if report.batches >= limit {
                report.stopped_by_limit = true;
                return Ok(report);
            }
        }
        let started = Instant::now();
        let deleted = delete_batch(options.batch_size).await?;
        let elapsed = started.elapsed();
        report.batches = report.batches.saturating_add(1);
        report.deleted_rows = report.deleted_rows.saturating_add(deleted);

        let mut extra_backoff = Duration::ZERO;
        if let Some(g) = &mut guard {
            let rows = usize::try_from(deleted).unwrap_or(usize::MAX);
            match g.record_batch(elapsed, rows) {
                BackfillGuardDecision::Continue => {}
                BackfillGuardDecision::SlowDown { backoff, .. } => {
                    extra_backoff = backoff;
                }
                BackfillGuardDecision::TripCircuit { reason, .. } => {
                    report.tripped_reason = Some(reason);
                    return Ok(report);
                }
            }
        }

        if deleted < options.batch_size {
            return Ok(report);
        }
        let pause = options.pause_between_batches.max(extra_backoff);
        if !pause.is_zero() {
            sleep(pause).await;
        }
    }
}
