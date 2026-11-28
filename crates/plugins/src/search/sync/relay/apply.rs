use super::chunks::{chunk_ids, chunks, fail_all, fail_one, report_abandoned, Chunk};
use super::mirror::Mirror;
use super::settle::Settle;
use super::{Pending, RelayReport, SyncRelay};
use crate::seaorm::sea_orm::DatabaseConnection;
use crate::search::sync::outbox;
use crate::search::sync::progress::Fence;
use crate::search::{IndexOperation, IndexWriter, OperationOutcome, SearchError};
use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// 单轮领取共享上下文：`deadline` 早于租约到期四分之一租约，超过该时刻停止向引擎提交新批次；`kept` 记录已发出请求但超时或在途的行，提前交还时跳过。
pub(in crate::search::sync) struct Round<'a> {
    pub db: &'a Arc<DatabaseConnection>,
    pub token: &'a str,
    pub deadline: Instant,
    pub report: &'a mut RelayReport,
    pub kept: &'a mut Vec<i64>,
}

impl Round<'_> {
    /// 超时请求仍可能在引擎侧生效，保留其租约至到期，避免在途请求被提前交还。
    fn timed_out(&mut self, chunk: &Chunk, keys: &BTreeMap<String, Pending>) {
        self.report.abandoned += chunk.len() as u64;
        self.kept.extend(chunk_ids(chunk, keys));
    }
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
            settle.unregistered(index, keys.values());
            return self.finish(round, index, settle).await;
        };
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
            // 缺失索引或不可达时标记待重建探测，并跳过本索引剩余批次统一按不可达退避。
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

    /// 序号不高于导入栅栏的变更可能晚于导入分页读取提交，换发递增序号后再入队同步。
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

    /// 单次引擎写入以本轮截止时刻为界；超时返回 `None` 并保留租约等待到期重领。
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
