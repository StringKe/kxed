//! Task 结局的失败分类：handler 已运行的结局不能当作「可重试」，确定未运行的才映射为 503。

use crate::TaskFailure;
use kxed_core::{AppErr, CallFailure, FailureClass, StatusCode};

impl<E> TaskFailure<E> {
    fn failure_code(&self) -> &'static str {
        match self {
            Self::Business(_) => "task_business",
            Self::Map(_) => "task_map_failed",
            Self::MapNotSealed => "task_map_not_sealed",
            Self::ChildFailed { .. } => "task_child_failed",
            Self::Children { .. } => "task_children_failed",
            Self::Reduce(_) => "task_reduce_failed",
            Self::Panic => "task_panicked",
            Self::Codec => "task_codec",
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

    fn failure_class(&self) -> FailureClass {
        match self {
            Self::NoExecutor | Self::NotExecuted { .. } => FailureClass::NotExecuted,
            Self::AttemptTimeout { .. } | Self::Indeterminate { .. } => FailureClass::Indeterminate,
            _ => FailureClass::Settled,
        }
    }

    /// 结局已定但 handler 确实运行过的变体：副作用可能已提交。
    fn handler_ran(&self) -> bool {
        matches!(
            self,
            Self::Business(_)
                | Self::Map(_)
                | Self::Reduce(_)
                | Self::RetryExhausted { .. }
                | Self::Panic
                | Self::ResultTooLarge { .. }
                | Self::ChildFailed { .. }
                | Self::Children { .. }
                | Self::MapNotSealed
                | Self::AttemptTimeout { .. }
                | Self::Indeterminate { .. }
        )
    }

    fn status(&self) -> StatusCode {
        match self.failure_class() {
            FailureClass::NotExecuted => StatusCode::SERVICE_UNAVAILABLE,
            FailureClass::Indeterminate => StatusCode::GATEWAY_TIMEOUT,
            FailureClass::Settled => StatusCode::INTERNAL_SERVER_ERROR,
        }
    }
}

impl<E: std::error::Error + 'static> CallFailure for TaskFailure<E> {
    fn code(&self) -> &'static str {
        self.failure_code()
    }

    fn class(&self) -> FailureClass {
        self.failure_class()
    }

    fn may_have_executed(&self) -> bool {
        self.handler_ran()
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
                AppErr::new(status, message).with_code(code)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn framework_outcomes_map_by_whether_the_handler_ran() {
        let not_run: TaskFailure<AppErr> = TaskFailure::NotExecuted { attempt: 1 };
        assert!(not_run.is_retryable());
        assert_eq!(
            AppErr::from(not_run).status(),
            StatusCode::SERVICE_UNAVAILABLE
        );
        let unknown: TaskFailure<AppErr> = TaskFailure::Indeterminate { attempt: 2 };
        assert!(unknown.may_have_executed());
        assert_eq!(AppErr::from(unknown).status(), StatusCode::GATEWAY_TIMEOUT);
        let panicked: TaskFailure<AppErr> = TaskFailure::Panic;
        assert!(panicked.may_have_executed() && !panicked.is_retryable());
        assert_eq!(AppErr::from(panicked).code(), Some("task_panicked"));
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
}
