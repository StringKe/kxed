use super::{Pending, RelayReport};
use crate::search::sync::dead_letter::DeadLetterEntry;
use crate::search::sync::sql::{millis, now_ms};
use crate::search::sync::store::SearchSyncStore;
use crate::search::sync::SyncSettings;
use crate::search::SearchError;
use kxed_utils::log_gate::LogWindow;
use std::collections::BTreeMap;
use std::time::Duration;

/// 一个索引一轮处理的结论，最后一次性落库：删除完成行、按尝试次数分组退避、移入 dead letter。
#[derive(Default)]
pub(super) struct Settle {
    done: Vec<i64>,
    applied: u64,
    ignored: u64,
    retry: BTreeMap<i64, (Vec<i64>, String)>,
    retried: u64,
    unavailable: Vec<i64>,
    unavailable_keys: u64,
    unregistered: bool,
    dead: Vec<(DeadLetterEntry, Vec<i64>)>,
}

const UNAVAILABLE: &str = "search engine is unavailable";
const UNREGISTERED: &str = "search index is not registered with the relay that claimed it";

impl Settle {
    pub fn applied(&mut self, pending: &Pending) {
        self.done.extend_from_slice(&pending.ids);
        self.applied += 1;
    }

    pub fn ignored(&mut self, pending: &Pending) {
        self.done.extend_from_slice(&pending.ids);
        self.ignored += 1;
    }

    /// 尝试次数已到上限时改为 dead letter。
    pub fn retry(&mut self, index: &str, key: &str, pending: &Pending, error: String, max: u32) {
        if pending.attempts >= i64::from(max) {
            let reason = format!("gave up after {} attempts: {error}", pending.attempts);
            self.dead(index, key, pending, reason);
            return;
        }
        let group = self
            .retry
            .entry(pending.attempts)
            .or_insert_with(|| (Vec::new(), String::new()));
        group.0.extend_from_slice(&pending.ids);
        group.1 = error;
        self.retried += 1;
    }

    pub fn dead(&mut self, index: &str, key: &str, pending: &Pending, reason: String) {
        let entry = DeadLetterEntry {
            index: index.to_owned(),
            key: key.to_owned(),
            seq: pending.seq,
            reason,
            attempts: pending.attempts,
        };
        self.dead.push((entry, pending.ids.clone()));
    }

    pub fn unavailable(&mut self, pending: &Pending) {
        self.unavailable.extend_from_slice(&pending.ids);
        self.unavailable_keys += 1;
    }

    /// 未在本实例 `SyncRegistry` 登记的索引行：按不可达退避且不递增 attempts，等待已登记该索引的实例领取。
    pub fn unregistered<'a>(&mut self, index: &str, keys: impl Iterator<Item = &'a Pending>) {
        let before = self.unavailable_keys;
        for pending in keys {
            self.unavailable(pending);
        }
        self.unregistered = true;
        static GATE: LogWindow = LogWindow::default_window();
        if let Some(suppressed) = GATE.admit_now() {
            tracing::warn!(
                index,
                keys = self.unavailable_keys - before,
                suppressed,
                "search sync relay claimed changes of an index it does not register; they go back to the outbox without consuming attempts"
            );
        }
    }

    pub fn has_unavailable(&self) -> bool {
        !self.unavailable.is_empty()
    }

    pub fn report(&self, index: &str, report: &mut RelayReport) {
        report.applied += self.applied;
        report.ignored += self.ignored;
        report.retried += self.retried;
        report.dead_lettered += self.dead.len() as u64;
        report.unavailable += self.unavailable_keys;
        let outcomes = [
            ("applied", self.applied),
            ("ignored", self.ignored),
            ("retryable", self.retried),
            ("failed", self.dead.len() as u64),
            ("unavailable", self.unavailable_keys),
        ];
        for (outcome, count) in outcomes {
            if count > 0 {
                metrics::counter!(
                    "kxed_search_sync_operations_total",
                    "index" => index.to_owned(),
                    "outcome" => outcome
                )
                .increment(count);
            }
        }
    }

    pub async fn commit(
        self,
        store: &dyn SearchSyncStore,
        token: &str,
        settings: &SyncSettings,
        unavailable_backoff: Duration,
    ) -> Result<(), SearchError> {
        store.delete_claimed(token, &self.done).await?;
        let now = now_ms();
        for (attempts, (ids, error)) in &self.retry {
            let attempts = u32::try_from(*attempts).unwrap_or(u32::MAX);
            let retry_at = now.saturating_add(millis(settings.backoff(attempts)));
            store
                .release_claimed(token, ids, retry_at, error, false)
                .await?;
        }
        let retry_at = now.saturating_add(millis(unavailable_backoff));
        let error = if self.unregistered {
            UNREGISTERED
        } else {
            UNAVAILABLE
        };
        store
            .release_claimed(token, &self.unavailable, retry_at, error, true)
            .await?;
        store.move_claimed_to_dead_letter(token, self.dead).await
    }
}
