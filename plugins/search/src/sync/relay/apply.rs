use super::mirror::Mirror;
use super::settle::Settle;
use super::{Pending, RelayReport, SyncRelay};
use crate::log_gate::LogGate;
use crate::sync::progress::Fence;
use crate::sync::registry::Loaded;
use crate::sync::{batch, outbox};
use crate::{EngineCapabilities, IndexOperation, IndexWriter, OperationOutcome, SearchError};
use kxed_plugin_seaorm::sea_orm::DatabaseConnection;
use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// 一轮领取共用的上下文。`deadline` 比租约到期早四分之一租约，过了它不再向引擎提交，
/// 缩小进程暂停后与接手者并发写入的窗口；`kept` 是请求已发出但超时或仍在途的行，提前交还时排除。
pub(in crate::sync) struct Round<'a> {
    pub db: &'a Arc<DatabaseConnection>,
    pub token: &'a str,
    pub deadline: Instant,
    pub report: &'a mut RelayReport,
    pub kept: &'a mut Vec<i64>,
}

type Chunk = Vec<(String, IndexOperation)>;

impl Round<'_> {
    /// 超时的请求仍可能在引擎生效，这些行保持租约到期，不能被数据库错误或停止提前交还给接手者。
    fn timed_out(&mut self, chunk: &Chunk, keys: &BTreeMap<String, Pending>) {
        self.report.abandoned += chunk.len() as u64;
        self.kept.extend(chunk_ids(chunk, keys));
    }
}

fn chunk_ids<'a>(
    chunk: &'a Chunk,
    keys: &'a BTreeMap<String, Pending>,
) -> impl Iterator<Item = i64> + 'a {
    chunk
        .iter()
        .flat_map(|(key, _)| keys[key].ids.iter().copied())
}

impl<E: IndexWriter> SyncRelay<E> {
    pub(super) async fn process(
        &self,
        round: &mut Round<'_>,
        index: &str,
        mut keys: BTreeMap<String, Pending>,
        fence: Option<&Fence>,
    ) -> Result<(), SearchError> {
        let max_attempts = self.settings().max_attempts;
        let mut settle = Settle::default();
        if let Some(fence) = fence {
            self.reissue(round, index, &mut keys, fence.seq).await?;
        }
        if keys.is_empty() {
            return Ok(());
        }
        let Some(entry) = self.registry.get(index) else {
            let error = SearchError::invalid(format!("index {index} is not registered for sync"));
            fail_all(&mut settle, index, &keys, &error, max_attempts);
            return self.finish(round, index, settle).await;
        };
        // 重建进行中时主索引名可能正处在 Typesense 删除同名 collection、尚未建好别名的缺口，此时 ensure 会建出遮蔽别名的空索引。
        let rebuilding = fence.is_some_and(|fence| !fence.targets.is_empty());
        if !rebuilding {
            if let Err(error) = self.prepare(&entry.schema).await {
                fail_all(&mut settle, index, &keys, &error, max_attempts);
                return self.finish(round, index, settle).await;
            }
        }
        let loaded = match (entry.load)(round.db.clone(), keys.keys().cloned().collect()).await {
            Ok(loaded) => loaded,
            Err(error) => {
                fail_all(&mut settle, index, &keys, &error, max_attempts);
                return self.finish(round, index, settle).await;
            }
        };
        let capabilities = self.search.engine().capabilities();
        let mut targets = fence.map_or_else(Vec::new, |fence| fence.targets.clone());
        let mut unreachable = false;
        let abandoned_before = round.report.abandoned;
        for chunk in chunks(
            index,
            loaded,
            &keys,
            capabilities,
            &mut settle,
            max_attempts,
        ) {
            if unreachable {
                for (key, _) in &chunk {
                    settle.unavailable(&keys[key]);
                }
                continue;
            }
            if Instant::now() >= round.deadline {
                round.report.abandoned += chunk.len() as u64;
                continue;
            }
            let ops: Vec<IndexOperation> = chunk.iter().map(|(_, op)| op.clone()).collect();
            // 没有外部版本时在途写入可能覆盖接手者的新写入：这一轮在写入中途被停止或丢弃，这批行也不提前交还。
            let in_flight = round.kept.len();
            if !capabilities.external_versions {
                round.kept.extend(chunk_ids(&chunk, &keys));
            }
            let Some(mut outcome) = self.bounded_write(round.deadline, index, ops.clone()).await
            else {
                round.kept.truncate(in_flight);
                round.timed_out(&chunk, &keys);
                continue;
            };
            // 引擎把写入缺失索引归为不可达：下一轮重新 ensure；主索引缺失时重建目标仍须双写，不能漏掉缺口期的变更。
            // 同索引余下的批次不再发送，按不可达退避。
            if outcome == Err(SearchError::Unavailable) {
                self.unprepare(index);
                unreachable = true;
            }
            if matches!(outcome, Ok(_) | Err(SearchError::Unavailable)) {
                let mirrored = self.mirror(round, index, &mut targets, &ops).await;
                round.kept.truncate(in_flight);
                match mirrored? {
                    Mirror::Written => {}
                    Mirror::Unavailable => outcome = Err(SearchError::Unavailable),
                    Mirror::TimedOut => {
                        round.timed_out(&chunk, &keys);
                        continue;
                    }
                }
            }
            round.kept.truncate(in_flight);
            metrics::counter!("kxed_search_sync_batches_total").increment(1);
            let outcomes = match outcome {
                Ok(outcomes) => outcomes,
                Err(error) => {
                    for (key, _) in &chunk {
                        fail_one(&mut settle, index, key, &keys[key], &error, max_attempts);
                    }
                    continue;
                }
            };
            if outcomes
                .iter()
                .any(|outcome| *outcome != OperationOutcome::Unavailable)
            {
                round.report.written += 1;
            }
            if !outcomes.contains(&OperationOutcome::Unavailable) {
                self.reachable(index);
            }
            for ((key, _), outcome) in chunk.iter().zip(outcomes) {
                let pending = &keys[key];
                match outcome {
                    OperationOutcome::Applied => settle.applied(pending),
                    OperationOutcome::Ignored => settle.ignored(pending),
                    OperationOutcome::Retryable(error) => {
                        settle.retry(index, key, pending, error, max_attempts);
                    }
                    OperationOutcome::Failed(reason) => settle.dead(index, key, pending, reason),
                    OperationOutcome::Unavailable => settle.unavailable(pending),
                }
            }
        }
        report_abandoned(index, round.report.abandoned - abandoned_before);
        self.finish(round, index, settle).await
    }

    /// 序号不高于导入版本的变更可能在导入读页之后才提交，按原序号写入会被导入版本压住；
    /// 换发新序号后按正常路径处理。
    async fn reissue(
        &self,
        round: &mut Round<'_>,
        index: &str,
        keys: &mut BTreeMap<String, Pending>,
        fence: i64,
    ) -> Result<(), SearchError> {
        let stale: Vec<String> = keys
            .iter()
            .filter(|(_, pending)| pending.seq <= fence)
            .map(|(key, _)| key.clone())
            .collect();
        if stale.is_empty() {
            return Ok(());
        }
        let mut ids = Vec::new();
        for key in &stale {
            if let Some(pending) = keys.remove(key) {
                ids.extend(pending.ids);
            }
        }
        outbox::reissue(&**round.db, round.token, index, &stale, &ids).await?;
        round.report.reissued += stale.len() as u64;
        metrics::counter!(
            "kxed_search_sync_operations_total",
            "index" => index.to_owned(),
            "outcome" => "reissued"
        )
        .increment(stale.len() as u64);
        Ok(())
    }

    /// 单次引擎写入以本轮截止时间为界，返回 `None` 表示超时：请求被放弃，行保持租约等待到期重领，
    /// 慢引擎不能在租约被接手之后才把旧读取写进去。
    pub(super) async fn bounded_write(
        &self,
        deadline: Instant,
        index: &str,
        ops: Vec<IndexOperation>,
    ) -> Option<Result<Vec<OperationOutcome>, SearchError>> {
        tokio::time::timeout_at(deadline.into(), self.write(index, ops))
            .await
            .ok()
    }

    async fn write(
        &self,
        index: &str,
        ops: Vec<IndexOperation>,
    ) -> Result<Vec<OperationOutcome>, SearchError> {
        let expected = ops.len();
        let outcomes = self.search.engine().upsert_batch(index, ops).await?;
        if outcomes.len() == expected {
            Ok(outcomes)
        } else {
            Err(SearchError::Engine(format!(
                "engine returned {} outcomes for {expected} operations",
                outcomes.len()
            )))
        }
    }

    async fn finish(
        &self,
        round: &mut Round<'_>,
        index: &str,
        settle: Settle,
    ) -> Result<(), SearchError> {
        settle.report(index, round.report);
        let backoff = if settle.has_unavailable() {
            self.unavailable_backoff(index)
        } else {
            Duration::ZERO
        };
        settle
            .commit(round.db, round.token, &self.settings(), backoff)
            .await
    }
}

/// 放弃的 key 保持租约，到期前不会被重领，attempts 已经加 1；持续放弃会把正常变更推向 dead letter。
fn report_abandoned(index: &str, count: u64) {
    if count == 0 {
        return;
    }
    metrics::counter!(
        "kxed_search_sync_operations_total",
        "index" => index.to_owned(),
        "outcome" => "abandoned"
    )
    .increment(count);
    static GATE: LogGate = LogGate::new();
    if let Some(suppressed) = GATE.admit() {
        tracing::warn!(
            index,
            keys = count,
            suppressed,
            "search sync relay abandoned keys at the round deadline; they are claimed again after the lease expires"
        );
    }
}

fn fail_one(
    settle: &mut Settle,
    index: &str,
    key: &str,
    pending: &Pending,
    error: &SearchError,
    max_attempts: u32,
) {
    if *error == SearchError::Unavailable {
        settle.unavailable(pending);
    } else {
        settle.retry(index, key, pending, error.to_string(), max_attempts);
    }
}

fn fail_all(
    settle: &mut Settle,
    index: &str,
    keys: &BTreeMap<String, Pending>,
    error: &SearchError,
    max_attempts: u32,
) {
    for (key, pending) in keys {
        fail_one(settle, index, key, pending, error, max_attempts);
    }
}

/// 单个文档超过引擎单批字节上限永远无法提交，直接进 dead letter。
fn chunks(
    index: &str,
    loaded: Vec<(String, Loaded)>,
    keys: &BTreeMap<String, Pending>,
    capabilities: EngineCapabilities,
    settle: &mut Settle,
    max_attempts: u32,
) -> Vec<Chunk> {
    let mut items = Vec::with_capacity(loaded.len());
    for (key, loaded) in loaded {
        let Some(pending) = keys.get(&key) else {
            continue;
        };
        let version = u64::try_from(pending.seq).unwrap_or_default();
        let op = match loaded {
            Loaded::Document(document) => IndexOperation::Upsert {
                key: key.clone(),
                version,
                document,
            },
            Loaded::Missing => IndexOperation::Delete {
                key: key.clone(),
                version,
            },
            Loaded::Broken(reason) => {
                settle.dead(index, &key, pending, reason);
                continue;
            }
            Loaded::Failed(reason) => {
                settle.retry(index, &key, pending, reason, max_attempts);
                continue;
            }
        };
        let size = batch::size(&op);
        if size > capabilities.max_batch_bytes {
            let reason = format!("document of {size} bytes exceeds the engine batch limit");
            settle.dead(index, &key, pending, reason);
            continue;
        }
        items.push(((key, op), size));
    }
    batch::split(items, capabilities)
}
