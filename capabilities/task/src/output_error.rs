use crate::{ResultReadError, TaskFailure, TaskOutcome};
use kxed_core::{AppErr, CallFailure, FailureClass, StatusCode};
use std::fmt::{Display, Formatter};

/// [`TaskHandle::output`](crate::TaskHandle::output) 的错误：除成功以外的每种终态，以及结果读不到。
/// handler 自己返回的错误（含 Map、Reduce 阶段与重试用尽的最后一次）都归 `Business`。
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TaskOutputError<E> {
    Business(E),
    Cancelled,
    DeadlineExceeded,
    Lost,
    /// 框架结局：panic、编解码、超限、未执行或结果未知等，分类见 [`TaskFailure`]。
    Failed(TaskFailure<E>),
    Read(ResultReadError),
}

impl<E> TaskOutputError<E> {
    pub(crate) fn split<O>(outcome: TaskOutcome<O, E>) -> Result<O, Self> {
        Err(match outcome {
            TaskOutcome::Succeeded(output) => return Ok(output),
            TaskOutcome::Cancelled => Self::Cancelled,
            TaskOutcome::DeadlineExceeded => Self::DeadlineExceeded,
            TaskOutcome::Lost => Self::Lost,
            TaskOutcome::Failed(failure) => match failure {
                TaskFailure::Business(error)
                | TaskFailure::Map(error)
                | TaskFailure::Reduce(error)
                | TaskFailure::RetryExhausted { last: error, .. } => Self::Business(error),
                other => Self::Failed(other),
            },
        })
    }
}

impl<E: Display> Display for TaskOutputError<E> {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Business(error) => write!(formatter, "Task failed: {error}"),
            Self::Cancelled => formatter.write_str("Task was cancelled"),
            Self::DeadlineExceeded => formatter.write_str("Task deadline elapsed"),
            Self::Lost => formatter.write_str("Task was lost"),
            Self::Failed(failure) => Display::fmt(failure, formatter),
            Self::Read(error) => Display::fmt(error, formatter),
        }
    }
}

impl<E> std::error::Error for TaskOutputError<E> where E: std::error::Error + 'static {}

/// 业务错误原样转换，handler 决定状态码；其余终态给出固定 code，`Failed` 与 `Read` 沿用各自已有的映射。
impl<E: Into<AppErr>> From<TaskOutputError<E>> for AppErr {
    fn from(error: TaskOutputError<E>) -> Self {
        let terminal = match error {
            TaskOutputError::Business(error) => return error.into(),
            TaskOutputError::Failed(failure) => return failure.into(),
            TaskOutputError::Read(error) => return error.into(),
            TaskOutputError::Cancelled => Terminal {
                code: "task_cancelled",
                status: StatusCode::CONFLICT,
                class: FailureClass::Settled,
                message: "task was cancelled",
            },
            TaskOutputError::DeadlineExceeded => Terminal {
                code: "task_deadline_exceeded",
                status: StatusCode::GATEWAY_TIMEOUT,
                class: FailureClass::Indeterminate,
                message: "task deadline elapsed",
            },
            TaskOutputError::Lost => Terminal {
                code: "task_lost",
                status: StatusCode::BAD_GATEWAY,
                class: FailureClass::Indeterminate,
                message: "task was lost",
            },
        };
        AppErr::new(terminal.status, terminal.message)
            .with_code(terminal.code)
            .with_failure(&terminal)
    }
}

/// 不含业务错误的终态：`E` 不一定实现 `Error`，单独把分类交给 `AppErr::with_failure`。
#[derive(Debug)]
struct Terminal {
    code: &'static str,
    status: StatusCode,
    class: FailureClass,
    message: &'static str,
}

impl Display for Terminal {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(self.message)
    }
}

impl std::error::Error for Terminal {}

impl CallFailure for Terminal {
    fn code(&self) -> &'static str {
        self.code
    }

    fn class(&self) -> FailureClass {
        self.class
    }

    /// 取消可能发生在 handler 运行途中，副作用不能当作没有发生。
    fn may_have_executed(&self) -> bool {
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn converted(error: TaskOutputError<AppErr>) -> AppErr {
        AppErr::from(error)
    }

    #[test]
    fn terminal_outcomes_map_to_fixed_codes() {
        for (error, status, code) in [
            (
                TaskOutputError::Cancelled,
                StatusCode::CONFLICT,
                "task_cancelled",
            ),
            (
                TaskOutputError::DeadlineExceeded,
                StatusCode::GATEWAY_TIMEOUT,
                "task_deadline_exceeded",
            ),
            (TaskOutputError::Lost, StatusCode::BAD_GATEWAY, "task_lost"),
        ] {
            let app = converted(error);
            assert_eq!(app.status(), status);
            assert_eq!(app.code(), Some(code));
            assert!(app.may_have_executed());
        }
    }

    #[test]
    fn handler_errors_from_every_stage_are_business_errors() {
        let paid = || AppErr::new(StatusCode::CONFLICT, "order is paid").with_code("order_paid");
        for failure in [
            TaskFailure::Business(paid()),
            TaskFailure::Map(paid()),
            TaskFailure::Reduce(paid()),
            TaskFailure::RetryExhausted {
                attempts: 3,
                last: paid(),
            },
        ] {
            let error = TaskOutputError::split::<()>(TaskOutcome::Failed(failure)).unwrap_err();
            assert!(matches!(error, TaskOutputError::Business(_)));
            let app = converted(error);
            assert_eq!(app.status(), StatusCode::CONFLICT);
            assert_eq!(app.code(), Some("order_paid"));
        }
    }

    #[test]
    fn framework_failures_and_read_errors_keep_their_existing_mapping() {
        let panicked =
            TaskOutputError::split::<()>(TaskOutcome::Failed(TaskFailure::<AppErr>::Panic))
                .unwrap_err();
        assert!(matches!(
            panicked,
            TaskOutputError::Failed(TaskFailure::Panic)
        ));
        assert_eq!(converted(panicked).code(), Some("task_panicked"));
        let expired = converted(TaskOutputError::Read(ResultReadError::ResultExpired));
        assert_eq!(expired.status(), StatusCode::GONE);
    }
}
