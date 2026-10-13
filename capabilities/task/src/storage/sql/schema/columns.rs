use super::catalog::{self, declared_type};
use crate::storage::sql::driver::Driver;
use crate::storage::TaskStoreError;
use kxed_core::audit::{actor_id_zero, ActorIdKind, SqlDialect};
use sea_orm::sea_query::{Expr, Query};
use sea_orm::ConnectionTrait;

/// 给已存在的表补审计列与后加整数列；存量行的时刻回填为迁移时刻，操作者为空串，读回时还原为 system，整数列为 0。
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
        if let Err(error) = database.execute_unprepared(&statement).await {
            // 没有迁移锁的数据库上另一个进程可能刚加了同一列，复查到列已存在即视为成功。
            if driver.migration_lock().is_some()
                || catalog::inspect(database, driver, kind)
                    .await?
                    .missing
                    .contains(&(table, column))
            {
                return Err(crate::storage::backend::unavailable(error));
            }
        }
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
        .map_err(crate::storage::backend::unavailable)?
        .ok_or(TaskStoreError::Unavailable)?
        .try_get::<i64>("", "clock")
        .map_err(|_| TaskStoreError::UnsupportedBackend)?;
    let time = chrono::DateTime::<chrono::Utc>::from_timestamp_millis(millis)
        .ok_or(TaskStoreError::UnsupportedBackend)?;
    // SQLite 字面量与 SQLx 绑定 `DateTime<Utc>` 的 `AutoSi` 编码一致，整秒不带 `.000`。
    Ok(match dialect.audit {
        SqlDialect::Sqlite => format!(
            "'{}'",
            time.to_rfc3339_opts(chrono::SecondsFormat::AutoSi, false)
        ),
        _ => format!("'{}'", time.format("%Y-%m-%d %H:%M:%S%.6f")),
    })
}
