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
    let options = if driver.dialect().audit == SqlDialect::TiDb {
        ""
    } else {
        " ALGORITHM=INPLACE LOCK=NONE"
    };
    for (table, index) in indexes(tables) {
        if !builds(driver, &index) || existing.contains(&(table.to_owned(), index.name.clone())) {
            continue;
        }
        let unique = if index.unique { "UNIQUE " } else { "" };
        let sql = format!(
            "CREATE {unique}INDEX {} ON {table} ({}){options}",
            index.name, index.columns
        );
        if let Err(error) = database.execute_unprepared(&sql).await {
            if !duplicate_index(&error) {
                return Err(unavailable(error));
            }
        }
    }
    Ok(())
}

/// 同时启动的另一个实例已经建好同名索引，随后还要按目录复核。
fn duplicate_index(error: &DbErr) -> bool {
    let (DbErr::Exec(RuntimeErr::SqlxError(error)) | DbErr::Query(RuntimeErr::SqlxError(error))) =
        error
    else {
        return false;
    };
    error
        .as_database_error()
        .and_then(|error| error.try_downcast_ref::<sea_orm::sqlx::mysql::MySqlDatabaseError>())
        .is_some_and(|error| error.number() == 1061)
}
