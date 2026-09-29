//! 后台 relay：租约领取 outbox 行，按 key 合并、回读业务行后批量写入引擎。状态机见 SYNC.md。

mod apply;
mod settle;

use super::outbox::{self, Claimed};
use super::progress;
use super::sql::{millis, now_ms};
use super::{status, SyncRegistry, SyncSettings};
use crate::{IndexSchema, IndexWriter, Search, SearchBackend, SearchError};
use apply::Round;
use kxed_core::plugin::{PluginResult, PluginStopToken};
use std::collections::{BTreeMap, HashSet};
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

static RELAY_SEQUENCE: AtomicU64 = AtomicU64::new(0);

/// 一轮 `run_once` 的计数。`claimed` 是领取的 outbox 行数，`keys` 是合并后的 key 数。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RelayReport {
    pub claimed: u64,
    pub keys: u64,
    pub applied: u64,
    pub ignored: u64,
    pub retried: u64,
    pub dead_lettered: u64,
    /// 序号不高于导入版本、被换发新序号重新入队的 key。
    pub reissued: u64,
    /// 租约将尽而放弃写入、留待租约过期后重领的 key。
    pub abandoned: u64,
}

/// 同一 key 在一次领取里的全部行，合并后只写一次，版本取最大序号。
pub(crate) struct Pending {
    pub ids: Vec<i64>,
    pub seq: i64,
    pub attempts: i64,
}

pub struct SyncRelay<E = SearchBackend> {
    pub(super) search: Arc<Search<E>>,
    pub(super) registry: Arc<SyncRegistry>,
    owner: String,
    claims: AtomicU64,
    unavailable: AtomicU32,
    prepared: Mutex<HashSet<String>>,
}

impl<E: IndexWriter> SyncRelay<E> {
    /// 运行参数取自 `search.sync_settings()`。同一进程可以有多个 relay，各自持有独立的租约令牌。
    pub fn new(search: Arc<Search<E>>, registry: Arc<SyncRegistry>) -> Self {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |elapsed| elapsed.as_nanos());
        let sequence = RELAY_SEQUENCE.fetch_add(1, Ordering::Relaxed);
        Self {
            search,
            registry,
            owner: format!("{:x}-{:x}-{sequence}", std::process::id(), nanos),
            claims: AtomicU64::new(0),
            unavailable: AtomicU32::new(0),
            prepared: Mutex::new(HashSet::new()),
        }
    }

    pub fn owner(&self) -> &str {
        &self.owner
    }

    pub fn search(&self) -> &Arc<Search<E>> {
        &self.search
    }

    pub(super) fn settings(&self) -> SyncSettings {
        *self.search.sync_settings()
    }

    /// 领取并处理一批。数据库错误直接返回，已领取的行在租约过期后被重领。
    pub async fn run_once(&self) -> Result<RelayReport, SearchError> {
        let db = self.search.database().clone();
        let settings = self.settings();
        let token = format!(
            "{}:{}",
            self.owner,
            self.claims.fetch_add(1, Ordering::Relaxed)
        );
        let started = Instant::now();
        let now = now_ms();
        let lease_until = now.saturating_add(millis(settings.lease));
        let rows = outbox::claim(&*db, &token, now, lease_until, settings.batch_size).await?;
        // 导入进度必须在领取之后读：领到的行都已提交，读不到的导入必然晚于这些行开始扫描。
        let fences = progress::fences(&*db).await?;
        let mut report = RelayReport {
            claimed: rows.len() as u64,
            ..RelayReport::default()
        };
        let mut round = Round {
            db: &db,
            token: &token,
            deadline: started + settings.lease - settings.lease / 4,
            report: &mut report,
        };
        for (index, keys) in group(rows) {
            round.report.keys += keys.len() as u64;
            self.process(&mut round, &index, keys, fences.get(&index))
                .await?;
        }
        status::publish(&*db, &self.registry).await?;
        Ok(report)
    }

    /// 反复 `run_once` 直到一轮领取为空或超时；用于测试、重建追平与运维排空。
    pub async fn drain(&self, timeout: Duration) -> Result<RelayReport, SearchError> {
        let started = Instant::now();
        let mut total = RelayReport::default();
        loop {
            let report = self.run_once().await?;
            accumulate(&mut total, &report);
            if report.claimed == 0 || started.elapsed() >= timeout {
                return Ok(total);
            }
        }
    }

    /// plugin 托管的循环：批满时立即继续，空闲或出错时等待轮询间隔；只在 stop 时返回。
    pub async fn run(self: Arc<Self>, stop: PluginStopToken) -> PluginResult {
        loop {
            let busy = tokio::select! {
                biased;
                () = stop.cancelled() => return Ok(()),
                result = self.run_once() => match result {
                    Ok(report) => report.claimed >= u64::from(self.settings().batch_size),
                    Err(error) => {
                        tracing::warn!(error = %error, "search sync relay round failed");
                        false
                    }
                },
            };
            if busy {
                continue;
            }
            tokio::select! {
                biased;
                () = stop.cancelled() => return Ok(()),
                () = tokio::time::sleep(self.settings().poll_interval) => {}
            }
        }
    }

    pub(super) async fn prepare(&self, schema: &IndexSchema) -> Result<(), SearchError> {
        let ready = self
            .prepared
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .contains(schema.index());
        if ready {
            return Ok(());
        }
        self.search.engine().ensure_index(schema).await?;
        self.prepared
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(schema.index().to_owned());
        Ok(())
    }

    /// 引擎整体不可达的连续次数决定退避，任一批成功后归零。
    fn unavailable_backoff(&self) -> Duration {
        let failures = self.unavailable.fetch_add(1, Ordering::Relaxed) + 1;
        self.settings().backoff(failures)
    }

    fn reachable(&self) {
        self.unavailable.store(0, Ordering::Relaxed);
    }
}

fn group(rows: Vec<Claimed>) -> BTreeMap<String, BTreeMap<String, Pending>> {
    let mut groups: BTreeMap<String, BTreeMap<String, Pending>> = BTreeMap::new();
    for row in rows {
        let pending = groups
            .entry(row.index)
            .or_default()
            .entry(row.key)
            .or_insert(Pending {
                ids: Vec::new(),
                seq: 0,
                attempts: 0,
            });
        pending.ids.push(row.id);
        pending.seq = pending.seq.max(row.id);
        pending.attempts = pending.attempts.max(row.attempts);
    }
    groups
}

fn accumulate(total: &mut RelayReport, report: &RelayReport) {
    total.claimed += report.claimed;
    total.keys += report.keys;
    total.applied += report.applied;
    total.ignored += report.ignored;
    total.retried += report.retried;
    total.dead_lettered += report.dead_lettered;
    total.reissued += report.reissued;
    total.abandoned += report.abandoned;
}
