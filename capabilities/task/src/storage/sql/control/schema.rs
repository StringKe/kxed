use super::CONTROL;
use crate::storage::sql::driver::Driver;
use crate::storage::TaskStoreError;
use sea_orm::sea_query::{Expr, Query};
use sea_orm::{ConnectionTrait, DatabaseConnection};

/// 控制表晚于其余表加入，单独探测与建表：表已存在时只读目录，不执行 DDL。
pub(in crate::storage::sql) async fn ensure(
    database: &DatabaseConnection,
    driver: &dyn Driver,
) -> Result<(), TaskStoreError> {
    if exists(database, driver).await? {
        return Ok(());
    }
    let options = driver.dialect().table_options;
    let statement = format!(
        "CREATE TABLE IF NOT EXISTS {CONTROL} (
            namespace VARCHAR(128) NOT NULL,
            kind BIGINT NOT NULL,
            name VARCHAR(128) NOT NULL,
            state BIGINT NOT NULL,
            until_unix_millis BIGINT NOT NULL,
            payload VARCHAR(2048) NOT NULL,
            PRIMARY KEY (namespace, kind, name)
        ){options}"
    );
    if let Err(error) = database.execute_unprepared(&statement).await {
        // IF NOT EXISTS 不排除并发首次创建时的系统目录冲突，复查到表已存在即视为成功。
        if !exists(database, driver).await? {
            return Err(crate::storage::backend::unavailable(error));
        }
    }
    Ok(())
}

async fn exists(
    database: &DatabaseConnection,
    driver: &dyn Driver,
) -> Result<bool, TaskStoreError> {
    let tables = format!("'{CONTROL}'");
    let query = Query::select()
        .expr_as(
            Expr::cust(format!("({})", driver.catalog(&tables, "''"))),
            "object_count",
        )
        .to_owned();
    let count = database
        .query_one(&query)
        .await
        .map_err(crate::storage::backend::unavailable)?
        .ok_or(TaskStoreError::Unavailable)?
        .try_get::<i64>("", "object_count")
        .map_err(crate::storage::backend::unavailable)?;
    Ok(count == 1)
}
