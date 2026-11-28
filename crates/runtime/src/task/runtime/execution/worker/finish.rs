use super::retry::{finish_attempt_timeout, finish_business, finish_retryable, snooze};
use super::slow;
use super::{WorkerDone, WorkerResult};
use crate::task::entry::{Entry, StoredOutcome};
use crate::task::runtime::{Execution, RuntimeShared};
use crate::task::TaskStatus;
use kxed_core::FailureClass;
use std::sync::Arc;

pub(in crate::task::runtime) fn finish_worker(shared: &RuntimeShared, done: WorkerDone) {
    shared.stop_running(done.entry.id);
    if let Some(elapsed) = done.ran {
        let ran = slow::RanAttempt {
            task: done.entry.name,
            task_id: done.entry.id,
            attempt: done.work.attempt,
            elapsed,
        };
        let declared = done.work.runner.slow_threshold();
        slow::observe(shared.settings.slow_threshold, declared, &ran);
    }
    if done.entry.cancellation.is_cancelled() {
        shared.finish(done.entry, TaskStatus::Cancelled, StoredOutcome::Cancelled);
        return;
    }
    let attempt = done.work.attempt;
    match done.result {
        WorkerResult::Cancelled | WorkerResult::Handoff { .. } => {
            shared.finish(done.entry, TaskStatus::Cancelled, StoredOutcome::Cancelled);
        }
        WorkerResult::AbsoluteDeadline => finish_deadline(shared, done.entry),
        WorkerResult::Snoozed(delay) => snooze(shared, done.entry, done.work, delay),
        WorkerResult::AttemptTimeout => finish_attempt_timeout(shared, done.entry, done.work),
        WorkerResult::NotExecuted => finish_retryable(
            shared,
            done.entry,
            done.work,
            FailureClass::NotExecuted,
            StoredOutcome::FailedNotExecuted { attempt },
        ),
        WorkerResult::Indeterminate => finish_retryable(
            shared,
            done.entry,
            done.work,
            FailureClass::Indeterminate,
            StoredOutcome::FailedIndeterminate { attempt },
        ),
        WorkerResult::Refused { class, ran } => {
            let outcome = if ran {
                StoredOutcome::FailedIndeterminate { attempt }
            } else {
                StoredOutcome::FailedNotExecuted { attempt }
            };
            finish_retryable(shared, done.entry, done.work, class, outcome);
        }
        WorkerResult::Panic(_) => finish_retryable(
            shared,
            done.entry,
            done.work,
            FailureClass::Indeterminate,
            StoredOutcome::FailedPanic,
        ),
        // 输入无法解码时处理器未运行，可换节点重试；耗尽重试次数后按编码失败结算。
        WorkerResult::Execution(Execution::InputUnreadable) => finish_retryable(
            shared,
            done.entry,
            done.work,
            FailureClass::NotExecuted,
            StoredOutcome::FailedCodec,
        ),
        WorkerResult::Execution(Execution::Codec) => {
            finish_failed(shared, done.entry, StoredOutcome::FailedCodec);
        }
        WorkerResult::Execution(Execution::ResultTooLarge) => finish_failed(
            shared,
            done.entry,
            StoredOutcome::FailedResultTooLarge {
                limit: done.work.result_limit,
            },
        ),
        WorkerResult::Execution(Execution::Success(value)) => {
            shared.finish(
                done.entry,
                TaskStatus::Succeeded,
                StoredOutcome::Succeeded(value),
            );
        }
        WorkerResult::Execution(Execution::Business(error)) => {
            finish_business(shared, done.entry, done.work, error);
        }
        WorkerResult::Execution(Execution::Reduce(_)) => {
            finish_failed(shared, done.entry, StoredOutcome::FailedCodec);
        }
        WorkerResult::NoExecutor => {
            finish_failed(shared, done.entry, StoredOutcome::FailedNoExecutor);
        }
    }
}

pub(super) fn finish_failed(shared: &RuntimeShared, entry: Arc<Entry>, outcome: StoredOutcome) {
    shared.finish(entry, TaskStatus::Failed, outcome);
}

pub(super) fn finish_deadline(shared: &RuntimeShared, entry: Arc<Entry>) {
    shared.finish(
        entry,
        TaskStatus::DeadlineExceeded,
        StoredOutcome::DeadlineExceeded,
    );
}
