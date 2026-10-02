//! 后台 relay：租约领取 outbox 行，按 key 合并、回读业务行后批量写入引擎。状态机见 SYNC.md。

mod apply;
mod mirror;
mod settle;
mod stop;

use super::outbox::{self, Claimed};
use super::progress;
use super::sql::{millis, now_ms};
use super::{status, SyncRegistry, SyncSettings};
use crate::log_gate::LogGate;
use crate::{IndexSchema, IndexWriter, Search, SearchBackend, SearchError};
use apply::Round;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};
use stop::{RoundClaim, StopBudget};
use tokio::sync::watch;

static RELAY_SEQUENCE: AtomicU64 = AtomicU64::new(0);
const STATUS_INTERVAL: Duration = Duration::from_secs(5);
/// 慢盘大积压时全表统计可能持续超时，独立的短期限让它不拖住下一轮领取。
const STATUS_TIMEOUT: Duration = Duration::from_secs(2);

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
    /// 租约将尽或引擎写入超过本轮截止时间而放弃、留待租约过期后重领的 key。
    pub abandoned: u64,
    /// 引擎接受的批次，不含全部条目都回 `Unavailable` 的批次。
    pub written: u64,
    /// 按不可达退避、不计 attempts 的 key。
    pub unavailable: u64,
}

impl RelayReport {
    /// 没有任何批写成功且出现过不可达或放弃：托管循环与追平据此退避，不因批满而立即继续。
    pub(in crate::sync) fn stalled(&self) -> bool {
        self.written == 0 && (self.unavailable > 0 || self.abandoned > 0)
    }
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
    unavailable: Mutex<HashMap<String, u32>>,
    prepared: Mutex<HashSet<String>>,
    published: Mutex<Option<Instant>>,
    status_interval: Duration,
    stop_deadline: watch::Sender<Option<StopBudget>>,
    /// 托管循环与手动推进的轮次中留有租约的令牌、开始时间与仍在途的行，停止时一并交还。
    held: Mutex<Vec<(String, Instant, Vec<i64>)>>,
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
            unavailable: Mutex::new(HashMap::new()),
            prepared: Mutex::new(HashSet::new()),
            published: Mutex::new(None),
            status_interval: STATUS_INTERVAL,
            stop_deadline: watch::channel(None).0,
            held: Mutex::new(Vec::new()),
        }
    }

    /// 积压统计的最小刷新间隔，默认 5 秒；`Duration::ZERO` 让每个成功的轮次都刷新。
    #[must_use]
    pub fn with_status_interval(mut self, interval: Duration) -> Self {
        self.status_interval = interval;
        self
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

    /// 领取并处理一批。数据库错误与调用方取消都立即交还本轮行并退还尝试次数，因租约将尽留下的租约由托管循环停止时交还；
    /// `stop_by` 之后返回 `Unavailable`，不再领取。
    pub async fn run_once(&self) -> Result<RelayReport, SearchError> {
        if self.stopping() {
            return Err(SearchError::Unavailable);
        }
        let token = self.next_token();
        let mut claim = RoundClaim::new(
            self.search.database().clone(),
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
        let claim = self.claims.fetch_add(1, Ordering::Relaxed);
        format!("{}:{claim}", self.owner)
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
                metrics::counter!("kxed_search_sync_relay_round_failures_total").increment(1);
                // 数据库错误不是这些变更的失败：立即交还并退还本次尝试，反复抖动不能把正常变更推向 dead letter。
                let until = Instant::now() + self.settings().lease / 4;
                self.surrender(&[token.to_owned()], kept, until).await;
            }
        }
        result
    }

    /// 积压统计要扫描整个 outbox（GROUP BY），空闲轮询与批满连续领取都按 `status_interval` 节流；
    /// 失败同样计入节流，否则统计持续超时时每个成功轮次都重跑全表扫描。失败只记录，不改变已结算的本轮结果。
    async fn publish_status(&self) {
        let last = *self
            .published
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if last.is_some_and(|at| at.elapsed() < self.status_interval) {
            return;
        }
        let budget = STATUS_TIMEOUT.min(self.settings().lease / 4);
        let refresh = status::publish(&**self.search.database(), &self.registry);
        let refreshed = tokio::time::timeout(budget, refresh)
            .await
            .unwrap_or(Err(SearchError::Unavailable));
        *self
            .published
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = Some(Instant::now());
        match refreshed {
            Ok(()) => {
                metrics::gauge!("kxed_search_sync_status_last_success_timestamp_seconds")
                    .set(now_ms() as f64 / 1_000.0);
            }
            Err(error) => {
                static GATE: LogGate = LogGate::new();
                if let Some(suppressed) = GATE.admit() {
                    tracing::warn!(error = %error, suppressed, "search sync status refresh failed");
                }
                metrics::counter!("kxed_search_sync_status_failures_total").increment(1);
            }
        }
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
        let rows = outbox::claim(&*db, token, now, lease_until, settings.batch_size).await?;
        // 导入进度必须在领取之后读：领到的行都已提交，读不到的导入必然晚于这些行开始扫描。
        let fences = progress::fences(&*db).await?;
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

    /// 索引被外部删除或端点换了实例时写入表现为不可达，丢掉缓存让下一轮重新 ensure。
    pub(super) fn unprepare(&self, index: &str) {
        self.prepared
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(index);
    }

    /// 按索引计连续不可达次数：缺失的 collection 或表只让该索引不可达，健康索引的成功不能清零它的退避。
    fn unavailable_backoff(&self, index: &str) -> Duration {
        let failures = {
            let mut counts = self
                .unavailable
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            let count = counts.entry(index.to_owned()).or_default();
            *count = count.saturating_add(1);
            *count
        };
        self.settings().backoff(failures)
    }

    fn reachable(&self, index: &str) {
        self.unavailable
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(index);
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
    total.written += report.written;
    total.unavailable += report.unavailable;
}

#[cfg(test)]
mod tests {
    use super::RelayReport;

    #[test]
    fn a_round_that_only_abandoned_keys_is_stalled() {
        let abandoned = RelayReport {
            abandoned: 1,
            ..RelayReport::default()
        };
        assert!(abandoned.stalled());
        assert!(!RelayReport {
            written: 1,
            ..abandoned
        }
        .stalled());
    }
}
