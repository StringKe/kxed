use super::settle::Settle;
use super::Pending;
use kxed_utils::log_gate::LogWindow;
use crate::search::sync::batch;
use crate::search::sync::registry::Loaded;
use crate::search::{EngineCapabilities, IndexOperation, SearchError};
use std::collections::BTreeMap;

pub(super) type Chunk = Vec<(String, IndexOperation)>;

pub(super) fn chunk_ids<'a>(
    chunk: &'a Chunk,
    keys: &'a BTreeMap<String, Pending>,
) -> impl Iterator<Item = i64> + 'a {
    chunk
        .iter()
        .flat_map(|(key, _)| keys[key].ids.iter().copied())
}

/// 被放弃的 key 保留当前租约至到期重领，已递增的 attempts 在持续放弃时会将异常变更推入 dead letter。
pub(super) fn report_abandoned(index: &str, count: u64) {
    if count == 0 {
        return;
    }
    metrics::counter!(
        "kxed_search_sync_operations_total",
        "index" => index.to_owned(),
        "outcome" => "abandoned"
    )
    .increment(count);
    static GATE: LogWindow = LogWindow::default_window();
    if let Some(suppressed) = GATE.admit_now() {
        tracing::warn!(
            index,
            keys = count,
            suppressed,
            "search sync relay abandoned keys at the round deadline; they are claimed again after the lease expires"
        );
    }
}

pub(super) fn fail_one(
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

pub(super) fn fail_all(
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

/// 单文档超过引擎单批字节上限时直接转入 dead letter，其余按批次上限切分。
pub(super) fn chunks(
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
