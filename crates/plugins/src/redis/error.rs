//! Fred 的命令错误与 `AppErr` 都是外部类型，孤儿规则下应用写不出两者之间的 `From`；这里按 Fred 的 error kind 分类后转换。

use fred::error::{Error, ErrorKind};
use kxed_core::{call_failure_error_of, AppErr, CallFailure, FailureClass, StatusCode};
use std::fmt;

/// 一次 Redis 命令失败对重发的含义。Display 不带 Fred 原文：原文可能含节点地址，要原文时在转换前自行记录。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum RedisError {
    /// 命令确定没有执行：认证、路由、配置、集群不可用或命令队列满，原样重发可能成功。
    Unavailable,
    /// 命令可能已经执行：发出后超时、断连、被取消，或读到无法归类的回包与服务端错误。
    Indeterminate,
    /// 命令或参数不合法（含 `WRONGTYPE`），或回包转不成请求的类型；重发得到同样结果。
    Rejected,
    /// 回包是 nil，调用方却要求非 `Option` 的类型。
    NotFound,
}

impl From<Error> for RedisError {
    fn from(error: Error) -> Self {
        match error.kind() {
            ErrorKind::Config
            | ErrorKind::Auth
            | ErrorKind::Routing
            | ErrorKind::Url
            | ErrorKind::Sentinel
            | ErrorKind::Cluster
            | ErrorKind::Backpressure => Self::Unavailable,
            ErrorKind::InvalidCommand | ErrorKind::InvalidArgument | ErrorKind::Parse => {
                Self::Rejected
            }
            ErrorKind::NotFound => Self::NotFound,
            _ => Self::Indeterminate,
        }
    }
}

impl fmt::Display for RedisError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::Unavailable => "redis is unavailable",
            Self::Indeterminate => "redis command outcome is unknown",
            Self::Rejected => "redis rejected the command or its reply type",
            Self::NotFound => "not found",
        })
    }
}

impl std::error::Error for RedisError {}

impl CallFailure for RedisError {
    fn code(&self) -> &'static str {
        match self {
            Self::Unavailable => "redis_unavailable",
            Self::Indeterminate => "redis_indeterminate",
            Self::Rejected => "redis_rejected",
            Self::NotFound => "not_found",
        }
    }

    fn class(&self) -> FailureClass {
        match self {
            Self::Unavailable => FailureClass::NotExecuted,
            Self::Indeterminate => FailureClass::Indeterminate,
            Self::Rejected | Self::NotFound => FailureClass::Settled,
        }
    }
}

impl From<RedisError> for AppErr {
    fn from(error: RedisError) -> Self {
        let status = match error {
            RedisError::Unavailable => StatusCode::SERVICE_UNAVAILABLE,
            RedisError::Indeterminate => StatusCode::GATEWAY_TIMEOUT,
            RedisError::Rejected => StatusCode::INTERNAL_SERVER_ERROR,
            RedisError::NotFound => StatusCode::NOT_FOUND,
        };
        call_failure_error_of(&error, status)
    }
}

/// handler 里执行命令后写 `.map_err(redis_error_of)?`。
pub fn redis_error_of(error: Error) -> AppErr {
    RedisError::from(error).into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fred_errors_map_by_whether_the_command_may_have_run() {
        let cases = [
            (
                ErrorKind::Backpressure,
                StatusCode::SERVICE_UNAVAILABLE,
                "redis_unavailable",
                FailureClass::NotExecuted,
            ),
            (
                ErrorKind::Auth,
                StatusCode::SERVICE_UNAVAILABLE,
                "redis_unavailable",
                FailureClass::NotExecuted,
            ),
            (
                ErrorKind::IO,
                StatusCode::GATEWAY_TIMEOUT,
                "redis_indeterminate",
                FailureClass::Indeterminate,
            ),
            (
                ErrorKind::Timeout,
                StatusCode::GATEWAY_TIMEOUT,
                "redis_indeterminate",
                FailureClass::Indeterminate,
            ),
            (
                ErrorKind::Unknown,
                StatusCode::GATEWAY_TIMEOUT,
                "redis_indeterminate",
                FailureClass::Indeterminate,
            ),
            (
                ErrorKind::InvalidArgument,
                StatusCode::INTERNAL_SERVER_ERROR,
                "redis_rejected",
                FailureClass::Settled,
            ),
            (
                ErrorKind::Parse,
                StatusCode::INTERNAL_SERVER_ERROR,
                "redis_rejected",
                FailureClass::Settled,
            ),
            (
                ErrorKind::NotFound,
                StatusCode::NOT_FOUND,
                "not_found",
                FailureClass::Settled,
            ),
        ];
        for (kind, status, code, class) in cases {
            let error = redis_error_of(Error::new(kind.clone(), "redis://user:secret@node:6379"));
            assert_eq!(error.status(), status, "{kind:?}");
            assert_eq!(error.code(), Some(code), "{kind:?}");
            assert_eq!(CallFailure::class(&error), class, "{kind:?}");
            assert!(!error.to_string().contains("secret"), "{kind:?}");
        }
    }
}
