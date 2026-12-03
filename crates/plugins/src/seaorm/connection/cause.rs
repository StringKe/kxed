use sea_orm::DbErr;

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
