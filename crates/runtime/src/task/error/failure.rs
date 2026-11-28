//! Task 结局的失败分类：handler 已运行的结局不能当作「可重试」，确定未运行的才映射为 503。

use crate::task::TaskFailure;
use kxed_core::{AppErr, CallFailure, FailureClass, StatusCode};

impl<E> TaskFailure<E> {
    pub(crate) fn failure_code(&self) -> &'static str {
        match self {
            Self::Business(_) => "task_business",
            Self::Map(_) => "task_map_failed",
            Self::MapNotSealed => "task_map_seal_required",
            Self::ChildFailed { .. } => "task_child_failed",
            Self::Children { .. } => "task_children_failed",
            Self::Reduce(_) => "task_reduce_failed",
            Self::Panic => "task_panic",
            Self::Codec => "task_codec_failed",
            Self::ResultTooLarge { .. } => "task_result_too_large",
            Self::AttemptTimeout { .. } => "task_attempt_timeout",
            Self::RetryExhausted { .. } => "task_retry_exhausted",
            Self::NoExecutor => "task_no_executor",
            Self::MapperStateTooLarge { .. } => "task_mapper_state_too_large",
            Self::NotExecuted { .. } => "task_not_executed",
            Self::Indeterminate { .. } => "task_indeterminate",
            Self::Unreadable => "task_unreadable",
        }
    }

    /// 框架结局的分类；带业务错误的变体由 `CallFailure` 实现委托业务错误，不经过这里。
    fn failure_class(&self) -> FailureClass {
        match self {
            Self::NoExecutor | Self::NotExecuted { .. } => FailureClass::NotExecuted,
            Self::AttemptTimeout { .. } | Self::Indeterminate { .. } | Self::Panic => {
                FailureClass::Indeterminate
            }
            _ => FailureClass::Settled,
        }
    }

    fn business(&self) -> Option<&E> {
        match self {
            Self::Business(error)
            | Self::Map(error)
            | Self::Reduce(error)
            | Self::RetryExhausted { last: error, .. } => Some(error),
            _ => None,
        }
    }

    /// 结局已定但 handler 确实运行过的框架变体：副作用可能已提交。
    fn handler_ran(&self) -> bool {
        matches!(
            self,
            Self::Panic
                | Self::ResultTooLarge { .. }
                | Self::ChildFailed { .. }
                | Self::Children { .. }
                | Self::MapNotSealed
                | Self::AttemptTimeout { .. }
                | Self::Indeterminate { .. }
        )
    }

    fn status(&self) -> StatusCode {
        if matches!(self, Self::Panic) {
            return StatusCode::INTERNAL_SERVER_ERROR;
        }
        match self.failure_class() {
            FailureClass::NotExecuted => StatusCode::SERVICE_UNAVAILABLE,
            FailureClass::Indeterminate => StatusCode::GATEWAY_TIMEOUT,
            FailureClass::Settled => StatusCode::INTERNAL_SERVER_ERROR,
        }
    }
}

/// 业务错误的分类只由业务错误自己决定，与 `TaskOutputError`、`?` 转出的 `AppErr` 同一结论。
impl<E: CallFailure + 'static> CallFailure for TaskFailure<E> {
    fn code(&self) -> &'static str {
        self.failure_code()
    }

    fn class(&self) -> FailureClass {
        self.business()
            .map_or_else(|| self.failure_class(), CallFailure::class)
    }

    fn may_have_executed(&self) -> bool {
        self.business()
            .map_or_else(|| self.handler_ran(), CallFailure::may_have_executed)
    }
}

/// 业务错误原样转成 `AppErr`（handler 自己决定状态码与 code，框架不改写 503），框架结局按失败分类映射。
impl<E: Into<AppErr>> From<TaskFailure<E>> for AppErr {
    fn from(failure: TaskFailure<E>) -> Self {
        let code = failure.failure_code();
        let status = failure.status();
        match failure {
            TaskFailure::Business(error)
            | TaskFailure::Map(error)
            | TaskFailure::Reduce(error)
            | TaskFailure::RetryExhausted { last: error, .. } => error.into(),
            other => {
                let message = match other.failure_class() {
                    FailureClass::NotExecuted => "task did not run",
                    FailureClass::Indeterminate => "task outcome is unknown",
                    FailureClass::Settled => "task failed",
                };
                let outcome = Outcome {
                    code,
                    class: other.failure_class(),
                    executed: other.handler_ran(),
                };
                AppErr::new(status, message)
                    .with_code(code)
                    .with_failure(&outcome)
            }
        }
    }
}

/// 不含业务错误的框架结局：`E` 不一定实现 `Error`，单独把分类交给 `AppErr::with_failure`。
#[derive(Debug)]
struct Outcome {
    code: &'static str,
    class: FailureClass,
    executed: bool,
}

impl std::fmt::Display for Outcome {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(self.code)
    }
}

impl std::error::Error for Outcome {}

impl CallFailure for Outcome {
    fn code(&self) -> &'static str {
        self.code
    }

    fn class(&self) -> FailureClass {
        self.class
    }

    fn may_have_executed(&self) -> bool {
        self.executed
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn framework_outcomes_map_by_whether_the_handler_ran() {
        let not_run: TaskFailure<AppErr> = TaskFailure::NotExecuted { attempt: 1 };
        assert_eq!(not_run.class(), FailureClass::NotExecuted);
        assert_eq!(
            AppErr::from(not_run).status(),
            StatusCode::SERVICE_UNAVAILABLE
        );
        let unknown: TaskFailure<AppErr> = TaskFailure::Indeterminate { attempt: 2 };
        assert!(unknown.may_have_executed());
        assert_eq!(AppErr::from(unknown).status(), StatusCode::GATEWAY_TIMEOUT);
        let panicked: TaskFailure<AppErr> = TaskFailure::Panic;
        assert_eq!(panicked.class(), FailureClass::Indeterminate);
        assert!(panicked.may_have_executed());
        let app = AppErr::from(panicked);
        assert_eq!(app.code(), Some("task_panic"));
        assert!(app.may_have_executed() && CallFailure::class(&app) == FailureClass::Indeterminate);
        let codec: TaskFailure<AppErr> = TaskFailure::Codec;
        assert_eq!(codec.class(), FailureClass::Settled);
        let no_executor: TaskFailure<AppErr> = TaskFailure::NoExecutor;
        assert!(!AppErr::from(no_executor).may_have_executed());
    }

    #[test]
    fn a_business_error_keeps_the_handler_status_and_code() {
        let business = TaskFailure::Business(
            AppErr::new(StatusCode::CONFLICT, "order is paid").with_code("order_paid"),
        );
        let app = AppErr::from(business);
        assert_eq!(app.status(), StatusCode::CONFLICT);
        assert_eq!(app.code(), Some("order_paid"));
        let busy = TaskFailure::Business(AppErr::from(kxed_core::Reject::Busy));
        assert_eq!(AppErr::from(busy).status(), StatusCode::SERVICE_UNAVAILABLE);
    }

    #[test]
    fn a_business_error_classifies_the_same_before_and_after_question_mark() {
        let error = |status| AppErr::new(status, "quota");
        for status in [StatusCode::SERVICE_UNAVAILABLE, StatusCode::CONFLICT] {
            for failure in [
                TaskFailure::Business(error(status)),
                TaskFailure::Map(error(status)),
                TaskFailure::Reduce(error(status)),
                TaskFailure::RetryExhausted {
                    attempts: 2,
                    last: error(status),
                },
            ] {
                let (class, executed) = (failure.class(), failure.may_have_executed());
                assert_eq!(class, FailureClass::of_status(status), "{status}");
                let app = AppErr::from(failure);
                assert_eq!(
                    (CallFailure::class(&app), app.may_have_executed()),
                    (class, executed)
                );
            }
        }
    }
}
