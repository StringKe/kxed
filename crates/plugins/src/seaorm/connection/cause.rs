use sea_orm::DbErr;
#[cfg(feature = "seaorm-migration")]
use sea_orm::{RuntimeErr, SqlxError};

/// 分类表只有 core 一份：`From<DbErr> for AppErr` 与本 plugin 的探测、日志按同一口径判定连接与瞬时错误。
pub use kxed_core::database::ErrorCause;

/// 返回给调用方的错误只有稳定类别，排障需要的原因只进日志。`DbErr` 的 Display 可能带连接串（例如未编译 driver 的报错），所以日志只写错误类别、数据库错误码与 IO/TLS 的系统描述。
pub(crate) fn warn(message: &'static str, error: &DbErr) {
    let cause = ErrorCause::of(error);
    tracing::warn!(
        kind = cause.kind,
        code = cause.code.as_deref(),
        error = cause.detail.as_deref(),
        "{message}"
    );
}

/// 迁移失败日志：保留具体迁移名、方向与脱敏后的数据库原始错误码/文本，不泄露连接串凭据。
#[cfg(feature = "seaorm-migration")]
pub(crate) fn warn_migration(
    message: &'static str,
    migration: Option<&str>,
    direction: Option<&str>,
    error: &DbErr,
) {
    let cause = ErrorCause::of(error);
    let diagnostic = migration_diagnostic(error);
    let detail = diagnostic.as_deref().or(cause.detail.as_deref());
    tracing::error!(
        migration,
        direction,
        kind = cause.kind,
        code = cause.code.as_deref(),
        error = detail,
        "{message}"
    );
}

/// 提取适合写入迁移诊断日志的脱敏数据库错误原文（包含 MySQL/TiDB 错误号与消息），跳过可能含连接串的 `DbErr::Conn`。
#[cfg(feature = "seaorm-migration")]
pub(crate) fn migration_diagnostic(error: &DbErr) -> Option<String> {
    match error {
        DbErr::Exec(RuntimeErr::SqlxError(sqlx)) | DbErr::Query(RuntimeErr::SqlxError(sqlx)) => {
            match sqlx.as_ref() {
                SqlxError::Database(db) => Some(redact_connection_urls(&db.to_string())),
                SqlxError::Io(io) => Some(format!("io error ({:?}): {io}", io.kind())),
                SqlxError::Tls(tls) => Some(format!("tls error: {tls}")),
                SqlxError::PoolTimedOut => Some("connection pool timed out".to_owned()),
                SqlxError::PoolClosed => Some("connection pool closed".to_owned()),
                _ => None,
            }
        }
        DbErr::Migration(msg) | DbErr::Custom(msg) => Some(redact_connection_urls(msg)),
        DbErr::Conn(_) | DbErr::ConnectionAcquire(_) => None,
        _ => None,
    }
}

/// 将任意形如 `scheme://userinfo@host` 的连接串凭据替换为 `<redacted>`，避免诊断日志泄露口令。
#[cfg(feature = "seaorm-migration")]
pub(crate) fn redact_connection_urls(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut rest = input;
    while let Some(scheme_pos) = rest.find("://") {
        let after_scheme = scheme_pos + 3;
        out.push_str(&rest[..after_scheme]);
        rest = &rest[after_scheme..];
        let boundary = rest
            .find(|c: char| c.is_whitespace() || matches!(c, '/' | '?' | '#' | '\'' | '"' | ')'))
            .unwrap_or(rest.len());
        let authority = &rest[..boundary];
        if let Some(at_pos) = authority.rfind('@') {
            out.push_str("<redacted>");
            out.push_str(&authority[at_pos..]);
            rest = &rest[boundary..];
        }
    }
    out.push_str(rest);
    out
}

pub(crate) fn debug(message: &'static str, error: &DbErr) {
    let cause = ErrorCause::of(error);
    tracing::debug!(
        kind = cause.kind,
        code = cause.code.as_deref(),
        error = cause.detail.as_deref(),
        "{message}"
    );
}

pub(crate) fn summary(error: &DbErr) -> String {
    ErrorCause::of(error).summary()
}
