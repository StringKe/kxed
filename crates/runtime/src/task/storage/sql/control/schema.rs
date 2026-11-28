use super::CONTROL;
use crate::task::storage::sql::driver::Driver;
use crate::task::storage::sql::schema;
use crate::task::storage::TaskStoreError;
use sea_orm::sea_query::{Expr, Query};
use sea_orm::{ConnectionTrait, DatabaseConnection, Statement};

/// 确保共享控制表 `kxed_task_control` 存在且列名符合当前结构；表已存在时仅读取系统目录，不执行 DDL。
pub(in crate::task::storage::sql) async fn ensure(
    database: &DatabaseConnection,
    driver: &dyn Driver,
) -> Result<(), TaskStoreError> {
    if exists(database, driver).await? {
        return check_columns(database, driver).await;
    }
    let options = driver.dialect().table_options;
    let statement = format!(
        "CREATE TABLE IF NOT EXISTS {CONTROL} (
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
        if !exists(database, driver).await? {
            return Err(crate::task::storage::backend::unavailable(error));
        }
    }
    Ok(())
}

/// 控制表包含不支持的列名时写 error 日志并返回 `SchemaMismatch`。
async fn check_columns(
    database: &DatabaseConnection,
    driver: &dyn Driver,
) -> Result<(), TaskStoreError> {
    let (unsupported, _) = schema::UNSUPPORTED_CONTROL_COLUMN;
    let statement = Statement::from_string(
        database.get_database_backend(),
        driver.columns(&[CONTROL], &[unsupported]),
    );
    let rows = database
        .query_all_raw(statement)
        .await
        .map_err(crate::task::storage::backend::unavailable)?;
    if rows.is_empty() {
        Ok(())
    } else {
        Err(schema::unsupported_column(
            CONTROL,
            schema::UNSUPPORTED_CONTROL_COLUMN,
        ))
    }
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
        .map_err(crate::task::storage::backend::unavailable)?
        .ok_or(TaskStoreError::Unavailable)?
        .try_get::<i64>("", "object_count")
        .map_err(crate::task::storage::backend::unavailable)?;
    Ok(count == 1)
}
