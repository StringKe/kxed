use crate::ErrorCause;
use kxed_core::{app_err_of, AppErr, CallFailure, FailureClass, StatusCode};
use sea_orm::{DbErr, SqlErr};
use std::fmt;

/// handler 里 `DbErr` 到 `AppErr` 的官方转换，经 [`DbResultExt::db`] 使用。
/// Display 与 Debug 不含 `DbErr` 原文，原文可能带连接串与 SQL。
pub struct DbError {
    kind: Kind,
    error: DbErr,
}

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

impl DbError {
    /// 日志可用的错误原因，与插件自身日志同一口径。
    pub fn cause(&self) -> ErrorCause {
        ErrorCause::of(&self.error)
    }

    pub fn into_inner(self) -> DbErr {
        self.error
    }
}

impl From<DbErr> for DbError {
    fn from(error: DbErr) -> Self {
        Self {
            kind: classify(&error),
            error,
        }
    }
}

/// 孤儿规则不允许 `From<DbErr> for AppErr`，`?` 没法直接转换 sea-orm 的结果；
/// `.db()?` 先转成 `DbError`，`?` 再经 `From<DbError>` 转成 `AppErr` 或业务错误枚举。
pub trait DbResultExt<T> {
    fn db(self) -> Result<T, DbError>;
}

impl<T> DbResultExt<T> for Result<T, DbErr> {
    fn db(self) -> Result<T, DbError> {
        self.map_err(DbError::from)
    }
}

/// 服务端回了错误包的语句没有生效；只有没拿到回包的执行期断连（`io`、`tls`、`protocol`、`worker_crashed`）结果未知。
fn classify(error: &DbErr) -> Kind {
    match error.sql_err() {
        Some(SqlErr::UniqueConstraintViolation(_)) => return Kind::Duplicate,
        Some(SqlErr::ForeignKeyConstraintViolation(_)) => return Kind::ForeignKey,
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

impl fmt::Display for DbError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self.kind {
            Kind::Unavailable => "database is unavailable",
            Kind::Busy => "database is busy",
            Kind::ConnectionLost => "database connection was lost; the statement may have executed",
            Kind::Duplicate => "record conflicts with an existing record",
            Kind::ForeignKey => "record violates a reference to another record",
            Kind::NotFound => "record not found",
            Kind::Other => "database error",
        })
    }
}

impl fmt::Debug for DbError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let cause = self.cause();
        formatter
            .debug_struct("DbError")
            .field("code", &self.code())
            .field("kind", &cause.kind)
            .field("database_code", &cause.code)
            .finish()
    }
}

impl std::error::Error for DbError {}

/// 连接、锁与超时类拒绝时语句没有生效，原样重发可能成功；约束冲突与记录缺失重发得到同样结果。
impl CallFailure for DbError {
    fn code(&self) -> &'static str {
        match self.kind {
            Kind::Unavailable => "database_unavailable",
            Kind::Busy => "database_busy",
            Kind::ConnectionLost => "database_connection_lost",
            Kind::Duplicate => "database_duplicate",
            Kind::ForeignKey => "database_foreign_key",
            Kind::NotFound => "database_not_found",
            Kind::Other => "database_error",
        }
    }

    fn class(&self) -> FailureClass {
        match self.kind {
            Kind::Unavailable | Kind::Busy => FailureClass::NotExecuted,
            Kind::ConnectionLost => FailureClass::Indeterminate,
            Kind::Duplicate | Kind::ForeignKey | Kind::NotFound | Kind::Other => {
                FailureClass::Settled
            }
        }
    }

    /// 未归类的库错误与转成 `AppErr::internal` 后同一结论：持久重试按 `Indeterminate` 退避重试。
    fn retry_class(&self) -> FailureClass {
        match self.kind {
            Kind::Other => FailureClass::Indeterminate,
            _ => self.class(),
        }
    }

    /// 与 [`Self::retry_class`] 同一依据：未归类的库错误分不出语句是否已生效，`?` 前后结论一致。
    fn may_have_executed(&self) -> bool {
        matches!(self.kind, Kind::ConnectionLost | Kind::Other)
    }
}

impl From<DbError> for AppErr {
    #[track_caller]
    fn from(error: DbError) -> Self {
        let status = match error.kind {
            Kind::Other => {
                let cause = error.cause();
                let code = cause.code.as_deref().unwrap_or("-");
                let detail = format!("database error kind={} code={code}", cause.kind);
                return AppErr::internal(detail)
                    .with_code(error.code())
                    .with_failure(&error);
            }
            Kind::Unavailable | Kind::Busy => StatusCode::SERVICE_UNAVAILABLE,
            Kind::ConnectionLost => StatusCode::GATEWAY_TIMEOUT,
            Kind::Duplicate | Kind::ForeignKey => StatusCode::CONFLICT,
            Kind::NotFound => StatusCode::NOT_FOUND,
        };
        app_err_of(&error, status)
    }
}
