use crate::task::storage::sql::driver::Driver;
use crate::task::storage::sql::TaskTables;
use crate::task::storage::TaskStoreError;
use sea_orm::sea_query::{Expr, Query};
use sea_orm::{ConnectionTrait, DatabaseConnection};

/// 确保共享控制表存在；表已存在时仅读取系统目录，不执行 DDL。
pub(in crate::task::storage::sql) async fn ensure(
    database: &DatabaseConnection,
    driver: &dyn Driver,
    tables: &TaskTables,
) -> Result<(), TaskStoreError> {
    let control = tables.control.as_str();
    if exists(database, driver, control).await? {
        return Ok(());
    }
    let options = driver.dialect().table_options;
    let statement = format!(
        "CREATE TABLE IF NOT EXISTS {control} (
            namespace VARCHAR(128) NOT NULL,
            kind BIGINT NOT NULL,
            name VARCHAR(128) NOT NULL,
            state BIGINT NOT NULL,
            until_unix_ms BIGINT NOT NULL,
            payload VARCHAR(2048) NOT NULL,
            PRIMARY KEY (namespace, kind, name)
        ){options}"
    );
    if let Err(error) = database.execute_unprepared(&statement).await {
        // IF NOT EXISTS 不排除并发首次创建时的系统目录冲突，复查到表已存在即视为成功。
        if !exists(database, driver, control).await? {
            return Err(crate::task::storage::backend::unavailable(error));
        }
    }
    Ok(())
}

async fn exists(
    database: &DatabaseConnection,
    driver: &dyn Driver,
    control: &str,
) -> Result<bool, TaskStoreError> {
    let tables = format!("'{control}'");
    let query = Query::select()
        .expr_as(
            Expr::cust(format!("({})", driver.catalog(&tables, "''"))),
            "object_count",
        )
        .to_owned();
    let count = database
        .query_one(&query)
        .await
        .map_err(crate::task::storage::backend::unavailable)?
        .ok_or(TaskStoreError::Unavailable)?
        .try_get::<i64>("", "object_count")
        .map_err(crate::task::storage::backend::unavailable)?;
    Ok(count == 1)
}
