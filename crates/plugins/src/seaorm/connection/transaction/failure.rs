//! 事务开启与提交失败转成 `AppErr` 后只剩稳定类别，数据库错误号在转换前记下。服务端报文原文可能带 SQL 片段与数据值，不写日志。

use kxed_core::database::ErrorCause;
use sea_orm::{DbErr, RuntimeErr, SqlErr, SqlxError};

#[derive(Clone, Copy)]
pub(super) enum Step {
    Begin,
    Commit,
}

/// 马上重放的冲突与业务预期内的约束冲突记 `debug`，其余记 `warn`。
pub(super) fn report(step: Step, error: &DbErr, replaying: bool) {
    let cause = ErrorCause::of(error);
    let number = server_number(error);
    let detail = cause.detail.as_deref().or_else(|| decode_failure(error));
    let message = match step {
        Step::Begin => "database transaction begin failed",
        Step::Commit => "database transaction commit failed",
    };
    let constraint = matches!(
        error.sql_err(),
        Some(SqlErr::UniqueConstraintViolation(_) | SqlErr::ForeignKeyConstraintViolation(_))
    );
    macro_rules! emit {
        ($level:ident) => {
            tracing::$level!(
                kind = cause.kind,
                code = cause.code.as_deref(),
                number,
                error = detail,
                "{message}"
            )
        };
    }
    if replaying || constraint {
        emit!(debug);
    } else {
        emit!(warn);
    }
}

fn sqlx_error(error: &DbErr) -> Option<&SqlxError> {
    match error {
        DbErr::Conn(RuntimeErr::SqlxError(error))
        | DbErr::Exec(RuntimeErr::SqlxError(error))
        | DbErr::Query(RuntimeErr::SqlxError(error)) => Some(error),
        _ => None,
    }
}

/// MySQL 与 TiDB 的错误号；`code` 字段里只有笼统的 SQLSTATE。
#[cfg(feature = "seaorm-mysql")]
fn server_number(error: &DbErr) -> Option<u16> {
    use sea_orm::sqlx::mysql::MySqlDatabaseError;

    match sqlx_error(error)? {
        SqlxError::Database(error) => error
            .try_downcast_ref::<MySqlDatabaseError>()
            .map(MySqlDatabaseError::number),
        _ => None,
    }
}

#[cfg(not(feature = "seaorm-mysql"))]
fn server_number(_: &DbErr) -> Option<u16> {
    None
}

/// 驱动解不开非 UTF-8 报文时只给 `Protocol`。解码失败的文本只含字节位置与驱动源码位置，可以写日志；其余协议错误文本不写。
fn decode_failure(error: &DbErr) -> Option<&str> {
    match sqlx_error(error)? {
        SqlxError::Protocol(text)
            if text.starts_with("invalid utf-8 sequence")
                || text.starts_with("incomplete utf-8 byte sequence") =>
        {
            Some(text)
        }
        _ => None,
    }
}
