//! 存量 `kxed_auth_records` 增量演进列定义与幂等安全补列。

use super::{unavailable, AuthError, AuthTables};
use crate::seaorm::sql::comments::column_comment;
use kxed_core::audit::{timestamp_type, SqlDialect};
use kxed_core::database::ErrorCause;
use sea_orm::ConnectionTrait;

/// 向前兼容增量演进列（存量旧表升级时幂等安全补齐，保证滚动升级零中断）。
pub(super) const EVOLVED_RECORD_COLUMNS: [&str; 6] = [
    "expires_at_utc",
    "last_seen_at_utc",
    "absolute_expires_at",
    "device_id",
    "amr_json",
    "active_single_device_key",
];

pub(super) fn ascii_bin_varchar(dialect: SqlDialect, len: usize) -> String {
    if dialect.is_mysql_family() {
        format!("VARCHAR({len}) CHARACTER SET ascii COLLATE ascii_bin NULL")
    } else {
        format!("VARCHAR({len}) NULL")
    }
}

pub(super) fn evolved_column_specs(
    dialect: SqlDialect,
) -> [(&'static str, String, &'static str); 6] {
    let ts = timestamp_type(dialect);
    [
        (
            "expires_at_utc",
            format!("{ts} NULL"),
            "会话有效过期时刻 UTC（闲置与绝对到期较早者）",
        ),
        (
            "last_seen_at_utc",
            format!("{ts} NULL"),
            "会话最近活跃时刻 UTC",
        ),
        (
            "absolute_expires_at",
            format!("{ts} NULL"),
            "会话绝对过期上限时刻 UTC，滑动续期不可越过",
        ),
        (
            "device_id",
            ascii_bin_varchar(dialect, 128),
            "客户端设备唯一标识（用于移动端请求头强校验）",
        ),
        (
            "amr_json",
            "TEXT NULL".to_owned(),
            "本次认证方式列表 JSON（RFC 8176 amr）",
        ),
        (
            "active_single_device_key",
            ascii_bin_varchar(dialect, 192),
            "单设备互斥占位键（活跃时非空唯一，撤销后置 NULL）",
        ),
    ]
}

pub(super) async fn selects(database: &impl ConnectionTrait, sql: &str) -> Result<bool, AuthError> {
    match database.execute_unprepared(sql).await {
        Ok(_) => Ok(true),
        Err(error) => {
            let cause = ErrorCause::of(&error);
            if cause.connection || cause.transient {
                Err(unavailable(error))
            } else {
                Ok(false)
            }
        }
    }
}

/// 幂等安全补齐存量 `kxed_auth_records` 缺少的增量演进列（并发重入时忽略重复列错误）。
pub(super) async fn evolve_records(
    database: &impl ConnectionTrait,
    dialect: SqlDialect,
    tables: &AuthTables,
) -> Result<(), AuthError> {
    let table = &tables.records;
    for (name, def, comment) in evolved_column_specs(dialect) {
        if selects(database, &format!("SELECT {name} FROM {table} WHERE 1 = 0")).await? {
            continue;
        }
        let col_comment = column_comment(dialect, comment);
        let alter = format!("ALTER TABLE {table} ADD COLUMN {name} {def}{col_comment}");
        if let Err(error) = database.execute_unprepared(&alter).await {
            if !selects(database, &format!("SELECT {name} FROM {table} WHERE 1 = 0")).await? {
                return Err(unavailable(error));
            }
        }
    }
    Ok(())
}
