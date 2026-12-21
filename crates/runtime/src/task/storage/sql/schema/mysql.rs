use super::{builds, indexes, Driver, TaskStoreError, TaskTables};
use crate::task::storage::backend::unavailable;
use crate::task::storage::sql::driver::quoted;
use kxed_core::audit::SqlDialect;
use sea_orm::{ConnectionTrait, DbBackend, DbErr, RuntimeErr, Statement};
use std::collections::HashSet;

pub(super) async fn add(
    database: &impl ConnectionTrait,
    driver: &dyn Driver,
    tables: &TaskTables,
) -> Result<(), TaskStoreError> {
    let names = quoted(&[&tables.records, &tables.cron_schedules]);
    let query = format!(
        "SELECT DISTINCT CAST(TABLE_NAME AS CHAR) AS table_name, CAST(INDEX_NAME AS CHAR) AS index_name
         FROM information_schema.statistics WHERE TABLE_SCHEMA = DATABASE() AND TABLE_NAME IN ({names})"
    );
    let mut existing = HashSet::<(String, String)>::new();
    for row in database
        .query_all_raw(Statement::from_string(DbBackend::MySql, query))
        .await
        .map_err(unavailable)?
    {
        existing.insert((
            row.try_get("", "table_name").map_err(unavailable)?,
            row.try_get("", "index_name").map_err(unavailable)?,
        ));
    }
    let tidb = driver.dialect().audit == SqlDialect::TiDb;
    let options = if tidb {
        ""
    } else {
        " ALGORITHM=INPLACE LOCK=NONE"
    };
    for (table, index) in indexes(tables) {
        if !builds(driver, &index) || existing.contains(&(table.to_owned(), index.name.clone())) {
            continue;
        }
        let unique = if index.unique { "UNIQUE " } else { "" };
        let comment = super::comments::inline_comment(driver.dialect().audit, index.comment);
        let sql = format!(
            "CREATE {unique}INDEX {} ON {table} ({}){comment}{options}",
            index.name, index.columns
        );
        let Err(error) = database.execute_unprepared(&sql).await else {
            continue;
        };
        match (tidb, mysql_number(&error)) {
            (false, Some(1061)) => continue,
            (true, Some(1061 | 8028)) => {
                ensure_visible(database, table, &index.name, &sql, error).await?;
            }
            _ => return Err(unavailable(error)),
        }
    }
    Ok(())
}

/// TiDB 的 1061 也可能表示后台 DDL 尚未结束。8028 表示并发 DDL 改变了元数据。
async fn ensure_visible(
    database: &impl ConnectionTrait,
    table: &str,
    index: &str,
    sql: &str,
    mut error: DbErr,
) -> Result<(), TaskStoreError> {
    let probe = Statement::from_sql_and_values(
        DbBackend::MySql,
        "SELECT 1 FROM information_schema.statistics WHERE table_schema = DATABASE() AND table_name = ? AND index_name = ? LIMIT 1",
        [table.into(), index.into()],
    );
    let budget = super::super::SqlTaskStoreConfig::default().startup_timeout;
    tokio::time::timeout(budget, async {
        while database
            .query_one_raw(probe.clone())
            .await
            .map_err(unavailable)?
            .is_none()
        {
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
            if mysql_number(&error) == Some(8028) {
                match database.execute_unprepared(sql).await {
                    Ok(_) => break,
                    Err(next) if matches!(mysql_number(&next), Some(1061 | 8028)) => error = next,
                    Err(next) => return Err(unavailable(next)),
                }
            }
        }
        Ok(())
    })
    .await
    .map_err(unavailable)?
}

fn mysql_number(error: &DbErr) -> Option<u16> {
    let (DbErr::Exec(RuntimeErr::SqlxError(error)) | DbErr::Query(RuntimeErr::SqlxError(error))) =
        error
    else {
        return None;
    };
    error
        .as_database_error()
        .and_then(|error| error.try_downcast_ref::<sea_orm::sqlx::mysql::MySqlDatabaseError>())
        .map(|error| error.number())
}
