use super::{finish_deadline, finish_failed};
use crate::entry::{Entry, StoredOutcome, WorkItem};
use crate::runtime::RuntimeShared;
use crate::{RetryableFailure, TaskStatus};
use std::sync::atomic::Ordering;
use std::sync::Arc;
use tokio::time::Instant;

pub(super) fn finish_retryable(
    shared: &RuntimeShared,
    entry: Arc<Entry>,
    work: WorkItem,
    failure: RetryableFailure,
    outcome: StoredOutcome,
) {
    if retry(shared, entry.clone(), work, failure).is_none() {
        finish_failed(shared, entry, outcome);
    }
}

pub(super) fn finish_business(
    shared: &RuntimeShared,
    entry: Arc<Entry>,
    work: WorkItem,
    error: bytes::Bytes,
) {
    let attempts = work.attempt.saturating_add(1);
    if !work.runner.business_retryable(&error) {
        finish_failed(shared, entry, StoredOutcome::FailedBusiness(error));
        return;
    }
    // 只有选入 Business 且次数用尽才叫 RetryExhausted；策略不重试业务错误时是首次失败的同一个 Business。
    let exhausted = work.retry.retries(RetryableFailure::Business)
        && attempts > 1
        && attempts >= work.retry.max_attempts();
    if retry(shared, entry.clone(), work, RetryableFailure::Business).is_some() {
        return;
    }
    let outcome = if exhausted {
        StoredOutcome::RetryExhausted {
            attempts,
            last: error,
        }
    } else {
        StoredOutcome::FailedBusiness(error)
    };
    finish_failed(shared, entry, outcome);
}

pub(super) fn finish_attempt_timeout(shared: &RuntimeShared, entry: Arc<Entry>, work: WorkItem) {
    let attempt = work.attempt;
    if retry(
        shared,
        entry.clone(),
        work,
        RetryableFailure::AttemptTimeout,
    )
    .is_none()
    {
        finish_failed(
            shared,
            entry,
            StoredOutcome::FailedAttemptTimeout { attempt },
        );
    }
}

fn retry(
    shared: &RuntimeShared,
    entry: Arc<Entry>,
    mut work: WorkItem,
    failure: RetryableFailure,
) -> Option<()> {
    // drain 期间 internal gate 继续接纳 retry：只有 stopping 才真的停手，
    // 否则滚动重启窗口内带 retry 的 Task 会被整批判成不可重试。
    if shared.stopping.load(Ordering::Acquire) {
        // 持久 retry 检查点已写入存储：终态结算会以仍有效的租约覆盖已排好的下一次 attempt。
        if work.retry_due.is_some() {
            shared.finish(entry, TaskStatus::Cancelled, StoredOutcome::Cancelled);
            return Some(());
        }
        return None;
    }
    if !work.retry.retries(failure) || work.attempt.saturating_add(1) >= work.retry.max_attempts() {
        return None;
    }
    let due = work
        .retry_due
        .take()
        .unwrap_or_else(|| Instant::now() + work.retry.delay(entry.id, work.attempt + 1));
    if work.deadline.is_some_and(|deadline| due >= deadline) {
        finish_deadline(shared, entry);
        return Some(());
    }
    work.attempt += 1;
    if entry.put_retry(work) {
        shared.push_retry(due, entry);
    }
    Some(())
}
