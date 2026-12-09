//! 后台 relay：租约领取 outbox 行，按 key 合并、回读业务行后批量写入引擎。状态机见 SYNC.md。

mod apply;
mod chunks;
mod mirror;
mod readiness;
mod report;
mod settle;
mod stop;
#[cfg(test)]
mod tests;

pub use report::RelayReport;

use super::outbox::ClaimedChange;
use super::sql::{millis, now_ms};
use super::store::{SearchSyncStore, SqlSearchSyncStore};
use super::{SyncRegistry, SyncSettings};
use crate::outbox::{LeaseOwner, StopGate};
use crate::search::{ConfiguredSearchEngine, IndexWriter, Search, SearchError};
use apply::Round;
use report::accumulate;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use stop::RoundClaim;

const STATUS_INTERVAL: Duration = Duration::from_secs(5);

/// 同一 key 在一次领取里的全部行，合并后只写一次，版本取最大序号。
pub(crate) struct Pending {
    pub ids: Vec<i64>,
    pub seq: i64,
    pub attempts: i64,
}

pub struct SyncRelay<E = ConfiguredSearchEngine> {
    pub(super) search: Arc<Search<E>>,
    pub(super) registry: Arc<SyncRegistry>,
    pub(super) store: Arc<dyn SearchSyncStore>,
    owner: LeaseOwner,
    unavailable: Mutex<HashMap<String, u32>>,
    prepared: Mutex<HashSet<String>>,
    published: Mutex<Option<Instant>>,
    /// 上次积压统计里有行的索引名：行被清除后下一次统计把它们的 gauge 置零。
    backlogged: Mutex<HashSet<String>>,
    status_interval: Duration,
    stop_gate: StopGate,
    /// 托管循环与手动推进的轮次中留有租约的令牌、开始时间与仍在途的行，停止时一并交还。
    held: Mutex<Vec<(String, Instant, Vec<i64>)>>,
}

impl<E: IndexWriter> SyncRelay<E> {
    /// 运行参数取自 `search.sync_settings()`。同一进程可以有多个 relay，各自持有独立的租约令牌。
    pub fn new(search: Arc<Search<E>>, registry: Arc<SyncRegistry>) -> Self {
        let store: Arc<dyn SearchSyncStore> =
            Arc::new(SqlSearchSyncStore::with_default_tables(search.database().clone()));
        Self::with_store(search, registry, store)
    }

    /// 使用自定义 [`SearchSyncStore`] 构造 relay。
    pub fn with_store(
        search: Arc<Search<E>>,
        registry: Arc<SyncRegistry>,
        store: Arc<dyn SearchSyncStore>,
    ) -> Self {
        Self {
            search,
            registry,
            store,
            owner: LeaseOwner::generated(""),
            unavailable: Mutex::new(HashMap::new()),
            prepared: Mutex::new(HashSet::new()),
            published: Mutex::new(None),
            backlogged: Mutex::new(HashSet::new()),
            status_interval: STATUS_INTERVAL,
            stop_gate: StopGate::new(),
            held: Mutex::new(Vec::new()),
        }
    }

    pub fn store(&self) -> &Arc<dyn SearchSyncStore> {
        &self.store
    }

    /// 积压统计的最小刷新间隔，默认 5 秒；`Duration::ZERO` 让每个成功的轮次都刷新。
    #[must_use]
    pub fn with_status_interval(mut self, interval: Duration) -> Self {
        self.status_interval = interval;
        self
    }

    pub fn owner(&self) -> &str {
        self.owner.prefix()
    }

    pub fn search(&self) -> &Arc<Search<E>> {
        &self.search
    }

    /// `with_sync` 登记的索引名。
    pub fn indexes(&self) -> impl Iterator<Item = &'static str> + '_ {
        self.registry.indexes()
    }

    pub(super) fn settings(&self) -> SyncSettings {
        *self.search.sync_settings()
    }

    /// 领取并处理一批。数据库错误与调用方取消都立即交还本轮行并退还尝试次数，因租约将尽留下的租约由托管循环停止时交还；`stop_by` 触发后直接返回 `Unavailable`。
    pub async fn run_once(&self) -> Result<RelayReport, SearchError> {
        if self.stopping() {
            return Err(SearchError::Unavailable);
        }
        let token = self.next_token();
        let mut claim = RoundClaim::new(
            self.store.clone(),
            token.clone(),
            self.settings().lease / 4,
        );
        let started = Instant::now();
        let result = self.round(&token, started, &mut claim.kept).await;
        if matches!(&result, Ok(report) if report.abandoned > 0) {
            self.hold(token, started, std::mem::take(&mut claim.kept));
        }
        claim.settle();
        result
    }

    fn next_token(&self) -> String {
        self.owner.next_token()
    }

    /// 一轮领取的截止时间：租约开始后四分之三租约。
    fn round_deadline(&self, started: Instant) -> Instant {
        started + self.settings().round_budget()
    }

    /// 轮次失败计数与最近成功时间让数据库故障期间的停滞可告警，积压 gauge 此时停在旧值。
    /// 数据库语句没有客户端期限，整轮以租约到期为界，超时与数据库错误一样交还本轮租约。
    /// `kept` 收集请求已发出但超时的行，交还时排除它们。
    async fn round(
        &self,
        token: &str,
        started: Instant,
        kept: &mut Vec<i64>,
    ) -> Result<RelayReport, SearchError> {
        let expiry = started + self.settings().lease;
        let applying = self.claim_and_apply(token, started, kept);
        let result = tokio::time::timeout_at(expiry.into(), applying)
            .await
            .unwrap_or(Err(SearchError::Unavailable));
        match &result {
            Ok(_) => {
                metrics::gauge!("kxed_search_sync_relay_last_success_timestamp_seconds")
                    .set(now_ms() as f64 / 1_000.0);
                self.publish_status().await;
            }
            Err(_) => {
                metrics::counter!("kxed_search_sync_relay_round_failure_total").increment(1);
                // 数据库错误不是这些变更的失败：立即交还并退还本次尝试，反复抖动不能把正常变更推向 dead letter。
                let until = Instant::now() + self.settings().lease / 4;
                self.surrender(&[token.to_owned()], kept, until).await;
            }
        }
        result
    }

    async fn claim_and_apply(
        &self,
        token: &str,
        started: Instant,
        kept: &mut Vec<i64>,
    ) -> Result<RelayReport, SearchError> {
        let db = self.search.database().clone();
        let settings = self.settings();
        let now = now_ms();
        let lease_until = now.saturating_add(millis(settings.lease));
        let rows = self
            .store
            .claim(token, now, lease_until, settings.batch_size)
            .await?;
        // 导入进度必须在领取之后读：领到的行都已提交，读不到的导入必然晚于这些行开始扫描。
        let fences = self.store.fences().await?;
        let mut report = RelayReport {
            claimed: rows.len() as u64,
            ..RelayReport::default()
        };
        let mut round = Round {
            db: &db,
            token,
            deadline: self.round_deadline(started),
            report: &mut report,
            kept,
        };
        for (index, keys) in group(rows) {
            round.report.keys += keys.len() as u64;
            self.process(&mut round, &index, keys, fences.get(&index))
                .await?;
        }
        Ok(report)
    }

    /// 反复 `run_once` 直到一轮领取为空或超时；用于测试、重建追平与运维排空。
    pub async fn drain_for(&self, timeout: Duration) -> Result<RelayReport, SearchError> {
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
}

fn group(rows: Vec<ClaimedChange>) -> BTreeMap<String, BTreeMap<String, Pending>> {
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
