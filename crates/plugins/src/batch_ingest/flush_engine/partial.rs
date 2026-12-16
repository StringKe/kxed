use super::{FlushOutcome, TrackedItem};
use crate::batch_ingest::BatchItemOutcome;

pub(super) struct PartialSplit<T> {
    pub(super) accepted: Vec<TrackedItem<T>>,
    pub(super) retryable: Vec<TrackedItem<T>>,
    pub(super) rejected: Vec<(TrackedItem<T>, String)>,
    pub(super) retry_message: Option<String>,
}

/// 按输入条目顺序拆解 [`BatchItemOutcome`]；回执长度不足时尾部未覆盖条目保守归入 `retryable`。
pub(super) fn split_partial_outcomes<T>(
    items: Vec<TrackedItem<T>>,
    outcomes: Vec<BatchItemOutcome>,
) -> PartialSplit<T> {
    let mut accepted = Vec::new();
    let mut retryable = Vec::new();
    let mut rejected = Vec::new();
    let mut retry_message = None;
    let mut outcomes_iter = outcomes.into_iter();

    for entry in items {
        match outcomes_iter.next() {
            Some(BatchItemOutcome::Accepted) => accepted.push(entry),
            Some(BatchItemOutcome::Rejected { message }) => rejected.push((entry, message)),
            Some(BatchItemOutcome::Retryable { message }) => {
                if retry_message.is_none() {
                    retry_message = Some(message);
                }
                retryable.push(entry);
            }
            None => {
                if retry_message.is_none() {
                    retry_message =
                        Some("missing per-item outcome in partial batch reply".to_owned());
                }
                retryable.push(entry);
            }
        }
    }

    PartialSplit {
        accepted,
        retryable,
        rejected,
        retry_message,
    }
}

pub(super) fn record_accepted<T>(accepted: Vec<TrackedItem<T>>, outcome: &mut FlushOutcome) {
    outcome.flushed_items += accepted.len();
    for entry in accepted {
        if let Some(id) = entry.record_id {
            outcome.ackable_ids.push(id);
        }
    }
}
