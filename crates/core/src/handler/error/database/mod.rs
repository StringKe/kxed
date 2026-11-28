//! `DbErr` 直接 `?` 成 `AppErr`：按连接、锁、约束与记录缺失分类，原文只进日志。

mod cause;
mod identity;
#[cfg(test)]
mod tests;

pub use cause::{
    is_connection_number, is_connection_sqlstate, is_transient_number, is_transient_sqlite,
    is_transient_sqlstate, ErrorCause,
};
pub use identity::{database_identity, same_table, server_identity, table_identity};

use crate::{call_failure_error_of, AppErr, CallFailure, FailureClass, StatusCode};
use sea_orm::sqlx::error::{DatabaseError, ErrorKind};
use sea_orm::{DbErr, RuntimeErr, SqlxError};
use std::fmt;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Unavailable,
    Busy,
    ConnectionLost,
    Duplicate,
    ForeignKey,
    NotFound,
    Other,
}

/// 服务端回了错误包的语句没有生效；只有没拿到回包的执行期断连结果未知。
fn classify(error: &DbErr) -> Kind {
    match database_error(error).map(|error| error.kind()) {
        Some(ErrorKind::UniqueViolation) => return Kind::Duplicate,
        Some(ErrorKind::ForeignKeyViolation) => return Kind::ForeignKey,
        _ => {}
    }
    if matches!(error, DbErr::RecordNotFound(_) | DbErr::RecordNotUpdated) {
        return Kind::NotFound;
    }
    let cause = ErrorCause::of(error);
    let executing = matches!(error, DbErr::Exec(_) | DbErr::Query(_));
    let lost = matches!(cause.kind, "io" | "tls" | "protocol" | "worker_crashed");
    if cause.connection && executing && lost {
        Kind::ConnectionLost
    } else if cause.connection {
        Kind::Unavailable
    } else if cause.transient {
        Kind::Busy
    } else {
        Kind::Other
    }
}

fn database_error(error: &DbErr) -> Option<&dyn DatabaseError> {
    match error {
        DbErr::Exec(RuntimeErr::SqlxError(error)) | DbErr::Query(RuntimeErr::SqlxError(error)) => {
            match &**error {
                SqlxError::Database(error) => Some(&**error),
                _ => None,
            }
        }
        _ => None,
    }
}

impl Kind {
    const fn code(self) -> &'static str {
        match self {
            Self::Unavailable => "database_unavailable",
            Self::Busy => "database_busy",
            Self::ConnectionLost => "database_connection_lost",
            Self::Duplicate => "database_unique_violation",
            Self::ForeignKey => "database_foreign_key_violation",
            Self::NotFound => "not_found",
            Self::Other => "database_failed",
        }
    }

    const fn status(self) -> StatusCode {
        match self {
            Self::Unavailable | Self::Busy => StatusCode::SERVICE_UNAVAILABLE,
            Self::ConnectionLost => StatusCode::GATEWAY_TIMEOUT,
            Self::Duplicate | Self::ForeignKey => StatusCode::CONFLICT,
            Self::NotFound => StatusCode::NOT_FOUND,
            Self::Other => StatusCode::INTERNAL_SERVER_ERROR,
        }
    }
}

impl fmt::Display for Kind {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::Unavailable => "database is unavailable",
            Self::Busy => "database is busy",
            Self::ConnectionLost => "database connection was lost; the statement may have executed",
            Self::Duplicate => "record conflicts with an existing record",
            Self::ForeignKey => "record violates a reference to another record",
            Self::NotFound => "not found",
            Self::Other => "database error",
        })
    }
}

impl std::error::Error for Kind {}

impl CallFailure for Kind {
    fn code(&self) -> &'static str {
        Kind::code(*self)
    }

    fn class(&self) -> FailureClass {
        match self {
            Self::Unavailable | Self::Busy => FailureClass::NotExecuted,
            Self::ConnectionLost | Self::Other => FailureClass::Indeterminate,
            Self::Duplicate | Self::ForeignKey | Self::NotFound => FailureClass::Settled,
        }
    }
}

/// 一个 code 只对应一种分类：`database_failed` 是 `Indeterminate`，后端不支持的操作另用这个 `Settled` 的码。
const BACKEND_UNSUPPORTED: &str = "database_backend_unsupported";

/// 未归类的库错误是 `AppErr::internal`：响应体不带原文，日志只写错误类别与数据库错误码，`DbErr` 原文可能带连接串与 SQL。
/// `BackendNotSupported` 在发出语句之前返回，换后端之前重试结果不变，是 `Settled` 的 [`AppErr::wiring`]。
impl From<DbErr> for AppErr {
    #[track_caller]
    fn from(error: DbErr) -> Self {
        if let DbErr::BackendNotSupported { db, ctx } = error {
            return AppErr::wiring(format_args!("database backend {db} does not support {ctx}"))
                .with_code(BACKEND_UNSUPPORTED);
        }
        let kind = classify(&error);
        if kind == Kind::Other {
            let cause = ErrorCause::of(&error);
            let code = cause.code.as_deref().unwrap_or("-");
            return AppErr::internal(format_args!(
                "database error kind={} code={code}",
                cause.kind
            ))
            .with_code(kind.code());
        }
        call_failure_error_of(&kind, kind.status())
    }
}

/// `Plugin::start` 里迁移、建表直接 `?`；与 `AppErr` 一样只写错误类别与数据库错误码。
impl From<DbErr> for crate::plugin::PluginError {
    fn from(error: DbErr) -> Self {
        let cause = ErrorCause::of(&error);
        let code = cause.code.as_deref().unwrap_or("-");
        format!("database error kind={} code={code}", cause.kind).into()
    }
}
