use super::WorkerResult;
use crate::task::TaskId;
use crate::task::context::AttemptControl;
use crate::task::entry::WorkItem;
use crate::task::metrics::AttemptOutcome;
use crate::task::middleware::Verdict;
use crate::task::registry::ErasedRunner;
use crate::task::runtime::Execution;
use crate::task::runtime::execution::dispatch::Dispatched;
use kxed_core::{CallFailure, CaughtPanic, FailureClass};
use tokio::time::Instant;

/// 持久模式从信封读回进度并经租约写入，显式内存模式沿用随重试带来的进度。
pub(super) fn attempt_control(work: &WorkItem) -> std::sync::Arc<AttemptControl> {
    let saved = match &work.durable {
        Some(lease) => lease.progress(),
        None => work.progress.clone(),
    };
    let (limit, sealer) = (work.runner.max_input_bytes(), work.runner.sealer());
    AttemptControl::new(work.attempt, limit, work.durable.clone(), sealer, saved)
}

/// handler 推迟自己后返回 `Ok`：推迟后已过执行期限时现在就按期限结算，不把记录与唯一键挂到期限之后；持久模式写回失败时租约已撤销，交还前按登记的推迟检查点补写。
pub(super) async fn snoozed(work: &WorkItem, delay: std::time::Duration) -> WorkerResult {
    let due = Instant::now().checked_add(delay);
    if work
        .deadline
        .is_some_and(|end| due.is_none_or(|due| due >= end))
    {
        return WorkerResult::AbsoluteDeadline;
    }
    match &work.durable {
        Some(lease) => {
            lease.retry(work.attempt, delay).await;
            WorkerResult::Cancelled
        }
        None => WorkerResult::Snoozed(delay),
    }
}

pub(super) fn dispatched(
    verdict: Verdict<Dispatched>,
    durable: bool,
    task_id: TaskId,
    attempt: u32,
) -> WorkerResult {
    let dispatched = match verdict {
        Verdict::Ran(dispatched) => dispatched,
        Verdict::Refused { error, ran } => return refused(&error, ran, task_id, attempt),
    };
    match dispatched {
        Dispatched::Execution(execution) => WorkerResult::Execution(execution),
        Dispatched::Panic => WorkerResult::Panic(CaughtPanic::default()),
        Dispatched::Unreachable if durable => WorkerResult::Handoff {
            started: false,
            immediate: false,
        },
        Dispatched::Interrupted if durable => WorkerResult::Handoff {
            started: true,
            immediate: false,
        },
        Dispatched::Unreachable | Dispatched::Rejected => WorkerResult::NotExecuted,
        Dispatched::Interrupted | Dispatched::Indeterminate => WorkerResult::Indeterminate,
        Dispatched::NoExecutor => WorkerResult::NoExecutor,
    }
}

/// handler 已经跑完时中间件的错误不能再算确定未执行，最少按结果未知重试。
fn refused(error: &kxed_core::AppErr, ran: bool, task_id: TaskId, attempt: u32) -> WorkerResult {
    let class = match error.class() {
        FailureClass::NotExecuted if ran => FailureClass::Indeterminate,
        class => class,
    };
    tracing::warn!(task_id = %task_id, attempt, code = error.code(), ran, class = ?class, error = %error, "Task middleware failed the attempt");
    WorkerResult::Refused { class, ran }
}

/// 一次 attempt 失败的分类，`RetryPolicy` 只看它决定是否重试；`None` 表示这个结局不进入重试判定。
pub(super) fn attempt_class(
    result: &WorkerResult,
    runner: &dyn ErasedRunner,
) -> Option<FailureClass> {
    match result {
        WorkerResult::Execution(Execution::Business(error)) => Some(runner.business_class(error)),
        WorkerResult::Execution(Execution::InputUnreadable) | WorkerResult::NotExecuted => {
            Some(FailureClass::NotExecuted)
        }
        WorkerResult::Panic(_) | WorkerResult::AttemptTimeout | WorkerResult::Indeterminate => {
            Some(FailureClass::Indeterminate)
        }
        WorkerResult::Refused { class, .. } => Some(*class),
        _ => None,
    }
}

pub(super) fn effective_timeout(
    absolute: Option<Instant>,
    attempt: Option<Instant>,
) -> Option<(Instant, WorkerResult)> {
    match (absolute, attempt) {
        (Some(absolute), Some(attempt)) if absolute <= attempt => {
            Some((absolute, WorkerResult::AbsoluteDeadline))
        }
        (Some(_), Some(attempt)) => Some((attempt, WorkerResult::AttemptTimeout)),
        (Some(absolute), None) => Some((absolute, WorkerResult::AbsoluteDeadline)),
        (None, Some(attempt)) => Some((attempt, WorkerResult::AttemptTimeout)),
        (None, None) => None,
    }
}

pub(super) fn attempt_outcome(result: &WorkerResult) -> Option<AttemptOutcome> {
    Some(match result {
        WorkerResult::Execution(Execution::Success(_)) => AttemptOutcome::Success,
        WorkerResult::Execution(Execution::Business(_)) => AttemptOutcome::Business,
        WorkerResult::Execution(
            Execution::Codec | Execution::InputUnreadable | Execution::Reduce(_),
        ) => AttemptOutcome::Codec,
        WorkerResult::Execution(Execution::ResultTooLarge) => AttemptOutcome::Codec,
        WorkerResult::Panic(_) => AttemptOutcome::Panic,
        WorkerResult::AttemptTimeout | WorkerResult::AbsoluteDeadline => AttemptOutcome::Timeout,
        WorkerResult::NotExecuted | WorkerResult::Refused { ran: false, .. } => {
            AttemptOutcome::NotExecuted
        }
        WorkerResult::Indeterminate | WorkerResult::Refused { ran: true, .. } => {
            AttemptOutcome::Indeterminate
        }
        WorkerResult::NoExecutor => AttemptOutcome::Lost,
        WorkerResult::Cancelled | WorkerResult::Handoff { .. } | WorkerResult::Snoozed(_) => {
            return None;
        }
    })
}
