//! 存量旧 Fly 迁移所需的 `<p>_user_profiles` 建表 DDL、中文注释与安全备份表命名辅助。

use super::catalog::map_err;
use crate::identity::compat::{AuditActorStamp, UtcTimestamp};
use crate::identity::error::IdentityError;
use crate::seaorm::SqlDialect;
use crate::seaorm::sql::comments::escape;
use crate::seaorm::sql::{placeholders, statement};
use kxed_core::database::validate_table_name;
use sea_orm::{ConnectionTrait, DbBackend, Value};
use time::{OffsetDateTime, PrimitiveDateTime};

const MYSQL_OPTIONS: &str = " ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_ci";

/// 为旧表生成合法备份表名（`<= 63` 字节，保留原表全量数据，绝不 DROP）。
pub(super) fn backup_table_name(table: &str) -> Result<String, IdentityError> {
    let suffix = "_legacy_fly_bak";
    let candidate = if table.len() + suffix.len() <= 63 {
        format!("{table}{suffix}")
    } else {
        let keep = 63 - suffix.len();
        format!("{}{suffix}", &table[..keep])
    };
    validate_table_name(&candidate).map_err(|err| IdentityError::Configuration(err.to_string()))?;
    Ok(candidate)
}

/// 跨方言重命名旧表至备份表。
pub(super) async fn rename_table(
    conn: &impl ConnectionTrait,
    from: &str,
    to: &str,
) -> Result<(), IdentityError> {
    conn.execute_unprepared(&format!("ALTER TABLE {from} RENAME TO {to}"))
        .await
        .map_err(map_err)?;
    Ok(())
}

/// 幂等创建 `<p>_user_profiles(user_id, display_name, 9 审计列)` 1:1 业务档案表（全中文注释）。
pub(super) async fn ensure_user_profiles_table(
    conn: &impl ConnectionTrait,
    dialect: SqlDialect,
    table: &str,
) -> Result<(), IdentityError> {
    validate_table_name(table).map_err(|err| IdentityError::Configuration(err.to_string()))?;
    let ts = match dialect {
        SqlDialect::MySql | SqlDialect::TiDb => "DATETIME(6)",
        SqlDialect::Postgres => "TIMESTAMPTZ(6)",
        SqlDialect::Sqlite => "TEXT",
    };
    let c = |text: &str| {
        if dialect.is_mysql_family() {
            format!(" COMMENT '{}'", escape(text))
        } else {
            String::new()
        }
    };
    let suffix = if dialect.is_mysql_family() {
        format!(
            "{MYSQL_OPTIONS} COMMENT='{}'",
            escape("用户基础展示档案表：承载从旧 Fly 账户拆迁的显示名与 9 列审计信息")
        )
    } else {
        String::new()
    };
    let ddl = format!(
        "CREATE TABLE IF NOT EXISTS {table} (\
            user_id BIGINT NOT NULL PRIMARY KEY{}, \
            display_name VARCHAR(255) NOT NULL{}, \
            created_at {ts} NOT NULL{}, \
            created_by_id BIGINT NULL{}, \
            created_by_type VARCHAR(32) NULL{}, \
            updated_at {ts} NOT NULL{}, \
            updated_by_id BIGINT NULL{}, \
            updated_by_type VARCHAR(32) NULL{}, \
            deleted_at {ts} NULL{}, \
            deleted_by_id BIGINT NULL{}, \
            deleted_by_type VARCHAR(32) NULL{}\
        ){suffix}",
        c("主体主键 ID，逻辑 1:1 关联 users.id"),
        c("用户展示名称"),
        c("创建时间（UTC）"),
        c("创建人主体 ID，系统任务为空"),
        c("创建人主体类型（employee/end_user/app）"),
        c("更新时间（UTC）"),
        c("最后更新人主体 ID，系统任务为空"),
        c("最后更新人主体类型（employee/end_user/app）"),
        c("软删除时间（UTC），为空表示未删除"),
        c("删除人主体 ID，系统任务为空"),
        c("删除人主体类型（employee/end_user/app）"),
    );
    conn.execute_unprepared(&ddl).await.map_err(map_err)?;
    Ok(())
}

/// 写入一条 `<p>_user_profiles` 档案记录。
pub(super) async fn insert_user_profile(
    conn: &impl ConnectionTrait,
    table: &str,
    user_id: i64,
    display_name: &str,
    now: UtcTimestamp,
    actor: &AuditActorStamp,
) -> Result<(), IdentityError> {
    let backend = conn.get_database_backend();
    let ts = encode_ts(backend, now);
    let null_ts = encode_opt_ts(backend, None);
    let sql = format!(
        "INSERT INTO {table} (user_id, display_name, created_at, created_by_id, created_by_type, \
         updated_at, updated_by_id, updated_by_type, deleted_at, deleted_by_id, deleted_by_type) \
         VALUES ({})",
        placeholders(11)
    );
    let vals: Vec<Value> = vec![
        user_id.into(),
        display_name.into(),
        ts.clone(),
        actor.actor_id.into(),
        actor.actor_type.clone().into(),
        ts,
        actor.actor_id.into(),
        actor.actor_type.clone().into(),
        null_ts,
        Option::<i64>::None.into(),
        Option::<String>::None.into(),
    ];
    conn.execute_raw(statement(backend, &sql, vals))
        .await
        .map_err(map_err)?;
    Ok(())
}

fn encode_ts(backend: DbBackend, ts: UtcTimestamp) -> Value {
    let nanos = i128::from(ts.as_unix_micros()) * 1_000;
    let dt = OffsetDateTime::from_unix_timestamp_nanos(nanos).unwrap_or(OffsetDateTime::UNIX_EPOCH);
    match backend {
        DbBackend::Sqlite => Value::String(Some(ts.to_fixed_rfc3339())),
        DbBackend::Postgres => Value::TimeDateTimeWithTimeZone(Some(dt)),
        _ => Value::TimeDateTime(Some(PrimitiveDateTime::new(dt.date(), dt.time()))),
    }
}

fn encode_opt_ts(backend: DbBackend, ts: Option<UtcTimestamp>) -> Value {
    match ts {
        Some(v) => encode_ts(backend, v),
        None => match backend {
            DbBackend::Sqlite => Value::String(None),
            DbBackend::Postgres => Value::TimeDateTimeWithTimeZone(None),
            _ => Value::TimeDateTime(None),
        },
    }
}
