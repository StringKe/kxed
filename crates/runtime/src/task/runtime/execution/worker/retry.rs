use super::{finish_deadline, finish_failed};
use crate::task::entry::{Entry, StoredOutcome, WorkItem};
use crate::task::runtime::RuntimeShared;
use crate::task::TaskStatus;
use kxed_core::FailureClass;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use tokio::time::Instant;

pub(super) fn finish_retryable(
    shared: &RuntimeShared,
    entry: Arc<Entry>,
    work: WorkItem,
    class: FailureClass,
    outcome: StoredOutcome,
) {
    if retry(shared, entry.clone(), work, class).is_none() {
        finish_failed(shared, entry, outcome);
    }
}

pub(super) fn finish_business(
    shared: &RuntimeShared,
    entry: Arc<Entry>,
    work: WorkItem,
    error: bytes::Bytes,
) {
    let class = work.runner.business_class(&error);
    if !class.can_retry(work.retry.is_idempotent()) {
        finish_failed(shared, entry, StoredOutcome::FailedBusiness(error));
        return;
    }
    // 只有可重试的业务错误用尽次数才叫 RetryExhausted；不重试的策略下是首次失败的同一个 Business。
    let attempts = work.attempt.saturating_add(1);
    let exhausted = attempts > 1 && attempts >= work.retry.max_attempts();
    if retry(shared, entry.clone(), work, class).is_some() {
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
    if retry(shared, entry.clone(), work, FailureClass::Indeterminate).is_none() {
        finish_failed(
            shared,
            entry,
            StoredOutcome::FailedAttemptTimeout { attempt },
        );
    }
}

/// 显式内存模式下的推迟处理：当前尝试进入重试队列而不扣减重试次数；处于停机状态时直接按取消结算。
pub(super) fn snooze(
    shared: &RuntimeShared,
    entry: Arc<Entry>,
    mut work: WorkItem,
    delay: std::time::Duration,
) {
    if shared.stopping.load(Ordering::Acquire) {
        shared.finish(entry, TaskStatus::Cancelled, StoredOutcome::Cancelled);
        return;
    }
    let due = Instant::now() + delay;
    work.trace.retry_at(due);
    if entry.put_retry(work) {
        shared.push_retry(due, entry);
    }
}

fn retry(
    shared: &RuntimeShared,
    entry: Arc<Entry>,
    mut work: WorkItem,
    class: FailureClass,
) -> Option<()> {
    // 排空阶段内部门控继续接纳重试，仅在进入 `stopping` 后停止调度。
    if shared.stopping.load(Ordering::Acquire) {
        // 持久 retry 检查点已写入存储：终态结算会以仍有效的租约覆盖已排好的下一次 attempt。
        if work.retry_due.is_some() {
            shared.finish(entry, TaskStatus::Cancelled, StoredOutcome::Cancelled);
            return Some(());
        }
        return None;
    }
    if !work.retry.retries_after(class, work.attempt) {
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
    work.trace.retry_at(due);
    if entry.put_retry(work) {
        shared.push_retry(due, entry);
    }
    Some(())
}
