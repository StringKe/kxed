use crate::fly::{ResourceError, ResourceErrorKind};
use sea_orm::{DatabaseTransaction, DbErr};
use std::{fmt, future::Future, time::Duration};

#[non_exhaustive]
#[derive(Debug)]
pub enum StoreError {
    Resource(ResourceError),
    Database(DbErr),
}

pub type StoreResult<T> = Result<T, StoreError>;

impl From<ResourceError> for StoreError {
    fn from(error: ResourceError) -> Self {
        Self::Resource(error)
    }
}

impl From<DbErr> for StoreError {
    fn from(error: DbErr) -> Self {
        Self::Database(error)
    }
}

impl fmt::Display for StoreError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Resource(error) => error.fmt(formatter),
            Self::Database(_) => formatter.write_str("Database operation failed"),
        }
    }
}

impl std::error::Error for StoreError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Resource(error) => Some(error),
            Self::Database(error) => Some(error),
        }
    }
}

/// 短于 Livecell 默认 `command_timeout`（20 s），否则命令期限先到，Unconfirmed 到不了页面。
pub(super) const COMMIT_TIMEOUT: Duration = Duration::from_secs(5);

/// 写事务的 COMMIT。它在独立任务里执行到底，超过期限只放弃等待，结果按未确认处理。
pub(super) async fn commit(transaction: DatabaseTransaction) -> StoreResult<()> {
    settle(transaction.commit(), COMMIT_TIMEOUT).await
}

pub(super) async fn settle<F>(commit: F, limit: Duration) -> StoreResult<()>
where
    F: Future<Output = Result<(), DbErr>> + Send + 'static,
{
    match tokio::time::timeout(limit, tokio::spawn(commit)).await {
        Ok(Ok(committed)) => committed.map_err(commit_failure),
        Ok(Err(error)) if error.is_panic() => std::panic::resume_unwind(error.into_panic()),
        Ok(Err(error)) => Err(commit_failure(DbErr::Custom(error.to_string()))),
        Err(_) => {
            tracing::error!(
                target: "kxed::livecell",
                timeout_ms = limit.as_millis() as u64,
                "Fly database commit outlived its deadline; outcome unknown"
            );
            Err(unconfirmed())
        }
    }
}

/// 写事务 COMMIT 的非 SQL 错误（连接断开、回执丢失）不能证明事务没有生效。数据库明确回滚时事务确定没有生效，按冲突让用户重试，表单保留。
pub(super) fn commit_failure(error: DbErr) -> StoreError {
    if let Some(code) = rollback_code(&error) {
        tracing::warn!(
            target: "kxed::livecell",
            code,
            "Fly database commit rolled back"
        );
        return ResourceError::builtin(ResourceErrorKind::Conflict, "fly-error-save-conflict")
            .into();
    }
    if error.sql_err().is_some() {
        return StoreError::Database(error);
    }
    let (kind, code) = log_cause(&error);
    tracing::error!(
        target: "kxed::livecell",
        kind,
        code = code.as_deref(),
        "Fly database commit outcome unknown"
    );
    unconfirmed()
}

/// 日志只记错误类别与数据库错误码：`DbErr` 原文可能带连接串、SQL 片段与字段值。
/// Fly 不依赖 kxed-core，这里按 `kxed_core::database::ErrorCause` 的同一词表与 code 取值，同一个数据库错误在 Fly 与 Task 日志里字段相同。
pub(super) fn log_cause(error: &DbErr) -> (&'static str, Option<String>) {
    match error {
        DbErr::ConnectionAcquire(sea_orm::ConnAcquireErr::Timeout) => ("pool_timeout", None),
        DbErr::ConnectionAcquire(_) => ("pool_closed", None),
        DbErr::Conn(error) | DbErr::Exec(error) | DbErr::Query(error) => runtime_cause(error),
        _ => ("other", None),
    }
}

#[cfg(any(
    feature = "fly-postgres",
    feature = "fly-mysql",
    feature = "fly-sqlite"
))]
fn runtime_cause(error: &sea_orm::RuntimeErr) -> (&'static str, Option<String>) {
    use sea_orm::{RuntimeErr, SqlxError};
    let RuntimeErr::SqlxError(error) = error else {
        return (internal_or_driver(error), None);
    };
    let kind = match error.as_ref() {
        SqlxError::Database(database) => {
            return ("database", database.code().map(|code| code.into_owned()));
        }
        SqlxError::Io(error) => return ("io", Some(format!("{:?}", error.kind()))),
        SqlxError::Tls(_) => "tls",
        SqlxError::Configuration(_) => "configuration",
        SqlxError::Protocol(_) => "protocol",
        SqlxError::PoolTimedOut => "pool_timeout",
        SqlxError::PoolClosed => "pool_closed",
        SqlxError::WorkerCrashed => "worker_crashed",
        _ => "driver",
    };
    (kind, None)
}

#[cfg(not(any(
    feature = "fly-postgres",
    feature = "fly-mysql",
    feature = "fly-sqlite"
)))]
fn runtime_cause(error: &sea_orm::RuntimeErr) -> (&'static str, Option<String>) {
    (internal_or_driver(error), None)
}

fn internal_or_driver(error: &sea_orm::RuntimeErr) -> &'static str {
    if matches!(error, sea_orm::RuntimeErr::Internal(_)) {
        "internal"
    } else {
        "driver"
    }
}

/// 数据库明确回滚了事务的错误码：PostgreSQL 与 MySQL 的 SQLSTATE `40001`（序列化失败）、PostgreSQL `40P01`（死锁）、MySQL 1213（死锁）、TiDB 9007（写冲突）与 8022（事务重试失败）。
pub(super) fn rolled_back(sqlstate: Option<&str>, number: Option<u16>) -> bool {
    matches!(sqlstate, Some("40001" | "40P01")) || matches!(number, Some(1213 | 9007 | 8022))
}

/// 命中 `rolled_back` 时返回错误号或 SQLSTATE，供日志记录。
pub(super) fn rollback_code(error: &DbErr) -> Option<String> {
    let (sqlstate, number) = database_codes(error)?;
    if !rolled_back(sqlstate.as_deref(), number) {
        return None;
    }
    number.map(|number| number.to_string()).or(sqlstate)
}

/// 驱动回报的数据库错误的 SQLSTATE 与 MySQL 错误号；连接、协议与超时类错误没有这两项。
#[cfg(any(
    feature = "fly-postgres",
    feature = "fly-mysql",
    feature = "fly-sqlite"
))]
fn database_codes(error: &DbErr) -> Option<(Option<String>, Option<u16>)> {
    use sea_orm::{RuntimeErr, SqlxError};
    let (DbErr::Exec(RuntimeErr::SqlxError(error))
    | DbErr::Query(RuntimeErr::SqlxError(error))
    | DbErr::Conn(RuntimeErr::SqlxError(error))) = error
    else {
        return None;
    };
    let SqlxError::Database(database) = error.as_ref() else {
        return None;
    };
    let sqlstate = database.code().map(|code| code.into_owned());
    Some((sqlstate, mysql_number(&**database)))
}

#[cfg(not(any(
    feature = "fly-postgres",
    feature = "fly-mysql",
    feature = "fly-sqlite"
)))]
fn database_codes(_: &DbErr) -> Option<(Option<String>, Option<u16>)> {
    None
}

/// 部分 MySQL 与 TiDB 回滚错误的 SQLSTATE 是通用的 `HY000`，只能按错误号区分。
#[cfg(feature = "fly-mysql")]
fn mysql_number(error: &(dyn sea_orm::sqlx::error::DatabaseError + 'static)) -> Option<u16> {
    error
        .try_downcast_ref::<sea_orm::sqlx::mysql::MySqlDatabaseError>()
        .map(|error| error.number())
}

#[cfg(all(
    not(feature = "fly-mysql"),
    any(feature = "fly-postgres", feature = "fly-sqlite")
))]
fn mysql_number(_: &(dyn sea_orm::sqlx::error::DatabaseError + 'static)) -> Option<u16> {
    None
}

fn unconfirmed() -> StoreError {
    ResourceError::builtin(ResourceErrorKind::Unconfirmed, "fly-error-save-unconfirmed").into()
}

impl From<StoreError> for ResourceError {
    fn from(error: StoreError) -> Self {
        match error {
            StoreError::Resource(error) => error,
            StoreError::Database(error) => error.into(),
        }
    }
}

/// 表格取数闭包返回 `RecordError`，store 的结果在那里同样直接 `?`，分类与 `ResourceError` 一致。
impl From<StoreError> for crate::sdui::table::RecordError {
    fn from(error: StoreError) -> Self {
        ResourceError::from(error).into()
    }
}

impl ResourceError {
    /// 将 SeaORM 数据库错误映射为面向前端的安全 `ResourceError`，底层 SQL 细节仅记入结构化日志。
    /// 约束冲突归为 `Conflict`，记录缺失归为 `NotFound`，确定未执行归为 `Failed`，其余归为 `Unconfirmed`。
    pub fn from_db(error: DbErr) -> Self {
        if let Some(sql_err) = error.sql_err() {
            let reason = match sql_err {
                sea_orm::SqlErr::UniqueConstraintViolation(_) => "unique_constraint",
                sea_orm::SqlErr::ForeignKeyConstraintViolation(_) => "foreign_key_constraint",
                _ => "sql_constraint",
            };
            tracing::warn!(
                target: "kxed::livecell",
                reason,
                "Fly database constraint violation"
            );
            return Self::builtin(ResourceErrorKind::Conflict, "fly-error-data-conflict");
        }
        if matches!(error, DbErr::RecordNotFound(_) | DbErr::RecordNotUpdated) {
            return Self::builtin(ResourceErrorKind::NotFound, "fly-record-not-found");
        }
        let (kind, code) = log_cause(&error);
        tracing::error!(
            target: "kxed::livecell",
            kind,
            code = code.as_deref(),
            "Fly database operation failed"
        );
        if not_executed(&error) {
            return Self::builtin(ResourceErrorKind::Failed, "fly-error-database-failed");
        }
        Self::operation(ResourceErrorKind::Unconfirmed)
    }
}

/// Resource service 里对 SeaORM 结果直接用 `?`：委托 [`ResourceError::from_db`] 保持统一分类与日志脱敏。
impl From<DbErr> for ResourceError {
    fn from(error: DbErr) -> Self {
        Self::from_db(error)
    }
}

/// 拿不到连接、连接池拒绝或数据库明确回滚时确定没有执行；锁等待超时等瞬时拒绝在 core 的 `AppErr` 分类里是 `NotExecuted`，这里仍按可能已执行处理，偏保守。
fn not_executed(error: &DbErr) -> bool {
    match error {
        DbErr::ConnectionAcquire(_) | DbErr::Conn(_) => true,
        _ => pool_rejected(error) || rollback_code(error).is_some(),
    }
}

#[cfg(any(
    feature = "fly-postgres",
    feature = "fly-mysql",
    feature = "fly-sqlite"
))]
fn pool_rejected(error: &DbErr) -> bool {
    use sea_orm::{RuntimeErr, SqlxError};
    let (DbErr::Exec(RuntimeErr::SqlxError(error)) | DbErr::Query(RuntimeErr::SqlxError(error))) =
        error
    else {
        return false;
    };
    matches!(
        error.as_ref(),
        SqlxError::PoolTimedOut | SqlxError::PoolClosed
    )
}

#[cfg(not(any(
    feature = "fly-postgres",
    feature = "fly-mysql",
    feature = "fly-sqlite"
)))]
fn pool_rejected(_: &DbErr) -> bool {
    false
}
