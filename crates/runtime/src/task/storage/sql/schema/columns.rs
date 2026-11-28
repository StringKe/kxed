use super::catalog::{self, declared_type};
use crate::task::storage::sql::driver::Driver;
use crate::task::storage::TaskStoreError;
use kxed_core::audit::{actor_id_zero, ActorIdKind, SqlDialect};
use sea_orm::sea_query::{Expr, Query};
use sea_orm::ConnectionTrait;

/// 为已存在表补齐缺失的审计列与扩展列；存量行时间列回填当前数据库时刻，操作者默认为空串（读取时还原为 `system`），整型列默认为 0。
pub(super) async fn add(
    database: &impl ConnectionTrait,
    driver: &dyn Driver,
    kind: ActorIdKind,
    missing: &[(&'static str, &'static str)],
) -> Result<(), TaskStoreError> {
    if missing.is_empty() {
        return Ok(());
    }
    let dialect = driver.dialect().audit;
    let migrated = migrated_at(database, driver).await?;
    for &(table, column) in missing {
        let mut definition = format!("{column} {}", declared_type(dialect, kind, column));
        if catalog::RECORD_COLUMNS.contains(&column) {
            definition = format!("{column} BIGINT NOT NULL DEFAULT 0");
        } else if column == catalog::TRACE_COLUMN {
            definition = format!("{column} {} NULL", catalog::trace_type(dialect));
        } else if column == catalog::EXCLUSIVE_COLUMN {
            definition = format!("{column} VARCHAR(128) NULL");
        } else if column.starts_with("deleted_") {
            definition.push_str(" NULL");
        } else if column.ends_with("_at") {
            definition.push_str(&format!(" NOT NULL DEFAULT {migrated}"));
        } else if column.ends_with("_by_id") {
            definition.push_str(&format!(
                " NOT NULL DEFAULT {}",
                actor_id_zero(dialect, kind)
            ));
        } else {
            definition.push_str(" NOT NULL DEFAULT ''");
        }
        let statement = format!("ALTER TABLE {table} ADD COLUMN {definition}");
        super::added(
            database,
            driver,
            kind,
            || statement.clone(),
            |catalog| catalog.missing.contains(&(table, column)),
        )
        .await?;
    }
    Ok(())
}

/// SQLite 与 MySQL 的 ADD COLUMN 只接受常量默认值，回填时刻取数据库时钟并写成字面量。
async fn migrated_at(
    database: &impl ConnectionTrait,
    driver: &dyn Driver,
) -> Result<String, TaskStoreError> {
    let dialect = driver.dialect();
    if dialect.audit == SqlDialect::Postgres {
        return Ok("CURRENT_TIMESTAMP".to_owned());
    }
    let clock = Query::select()
        .expr_as(Expr::cust(dialect.clock), "clock")
        .to_owned();
    let millis = database
        .query_one(&clock)
        .await
        .map_err(crate::task::storage::backend::unavailable)?
        .ok_or(TaskStoreError::Unavailable)?
        .try_get::<i64>("", "clock")
        .map_err(|_| TaskStoreError::UnsupportedBackend)?;
    let time = time::OffsetDateTime::from_unix_timestamp_nanos(i128::from(millis) * 1_000_000)
        .map_err(|_| TaskStoreError::UnsupportedBackend)?;
    // SQLite 字面量与 SQLx 绑定 `OffsetDateTime` 的 `Rfc3339` 编码一致，整秒不带小数。
    Ok(match dialect.audit {
        SqlDialect::Sqlite => format!(
            "'{}'",
            time.format(&time::format_description::well_known::Rfc3339)
                .map_err(|_| TaskStoreError::UnsupportedBackend)?
        ),
        _ => format!(
            "'{}'",
            time.format(time::macros::format_description!(
                "[year]-[month]-[day] [hour]:[minute]:[second].[subsecond digits:6]"
            ))
            .map_err(|_| TaskStoreError::UnsupportedBackend)?
        ),
    })
}
