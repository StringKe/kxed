//! Fred 的命令错误与 `AppErr` 都是外部类型，孤儿规则下应用写不出两者之间的 `From`；这里按 Fred 的 error kind 分类后转换。

use fred::error::{Error, ErrorKind};
use kxed_core::AppErr;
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
            #[cfg(feature = "redis-replicas")]
            ErrorKind::Replica => Self::Unavailable,
            ErrorKind::InvalidCommand | ErrorKind::InvalidArgument | ErrorKind::Parse => {
                Self::Rejected
            }
            ErrorKind::NotFound => Self::NotFound,
            ErrorKind::Unknown => classify_server_reply(error.details()),
            _ => Self::Indeterminate,
        }
    }
}

/// Fred 对多数服务端回复错误统一归入 `ErrorKind::Unknown`；对语义明确的 Redis/Valkey 协议前缀做细分。
fn classify_server_reply(details: &str) -> RedisError {
    match details.split_whitespace().next().unwrap_or("") {
        "CROSSSLOT" => RedisError::Rejected,
        "TRYAGAIN" | "READONLY" | "CLUSTERDOWN" | "LOADING" | "MASTERDOWN" | "NOREPLICAS"
        | "NOPERM" => RedisError::Unavailable,
        _ => RedisError::Indeterminate,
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

kxed_core::impl_call_failure!(RedisError {
    RedisError::Unavailable => ("redis_unavailable", NotExecuted, SERVICE_UNAVAILABLE),
    RedisError::Indeterminate => ("redis_indeterminate", Indeterminate, GATEWAY_TIMEOUT),
    RedisError::Rejected => ("redis_rejected", Settled, INTERNAL_SERVER_ERROR),
    RedisError::NotFound => ("not_found", Settled, NOT_FOUND),
});

/// handler 里执行命令后写 `.map_err(redis_error_of)?`。
pub fn redis_error_of(error: Error) -> AppErr {
    RedisError::from(error).into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use kxed_core::{CallFailure, FailureClass, StatusCode};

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

    #[test]
    fn cluster_and_server_reply_prefixes_map_accurately_without_leaking_details() {
        let cases = [
            (
                "CROSSSLOT Keys in request don't hash to the same slot (secret)",
                StatusCode::INTERNAL_SERVER_ERROR,
                "redis_rejected",
                FailureClass::Settled,
            ),
            (
                "TRYAGAIN Multiple keys request during rehashing of slot (secret)",
                StatusCode::SERVICE_UNAVAILABLE,
                "redis_unavailable",
                FailureClass::NotExecuted,
            ),
            (
                "READONLY You can't write against a read only replica (secret)",
                StatusCode::SERVICE_UNAVAILABLE,
                "redis_unavailable",
                FailureClass::NotExecuted,
            ),
            (
                "CLUSTERDOWN Hash slot not served (secret)",
                StatusCode::SERVICE_UNAVAILABLE,
                "redis_unavailable",
                FailureClass::NotExecuted,
            ),
            (
                "LOADING Valkey is loading the dataset in memory (secret)",
                StatusCode::SERVICE_UNAVAILABLE,
                "redis_unavailable",
                FailureClass::NotExecuted,
            ),
            (
                "MASTERDOWN Link with MASTER is down (secret)",
                StatusCode::SERVICE_UNAVAILABLE,
                "redis_unavailable",
                FailureClass::NotExecuted,
            ),
            (
                "NOREPLICAS Not enough good replicas to write (secret)",
                StatusCode::SERVICE_UNAVAILABLE,
                "redis_unavailable",
                FailureClass::NotExecuted,
            ),
            (
                "NOPERM this user has no permissions (secret)",
                StatusCode::SERVICE_UNAVAILABLE,
                "redis_unavailable",
                FailureClass::NotExecuted,
            ),
        ];
        for (details, status, code, class) in cases {
            let error = redis_error_of(Error::new(ErrorKind::Unknown, details));
            assert_eq!(error.status(), status, "{details}");
            assert_eq!(error.code(), Some(code), "{details}");
            assert_eq!(CallFailure::class(&error), class, "{details}");
            assert!(!error.to_string().contains("secret"), "{details}");
        }

        #[cfg(feature = "redis-replicas")]
        {
            let error = redis_error_of(Error::new(ErrorKind::Replica, "replica secret"));
            assert_eq!(error.status(), StatusCode::SERVICE_UNAVAILABLE);
            assert_eq!(error.code(), Some("redis_unavailable"));
            assert_eq!(CallFailure::class(&error), FailureClass::NotExecuted);
            assert!(!error.to_string().contains("secret"));
        }
    }
}
