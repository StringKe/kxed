use crate::task::storage::sql::driver::{quoted, Driver};
use crate::task::storage::sql::TaskTables;
use crate::task::storage::TaskStoreError;
use kxed_core::audit::{actor_id_type, timestamp_type, ActorIdKind, SqlDialect, AUDIT_COLUMNS};
use sea_orm::sea_query::{Expr, Query};
use sea_orm::{ConnectionTrait, Statement};
use std::collections::HashMap;

pub(super) fn trace_type(dialect: SqlDialect) -> &'static str {
    match dialect {
        SqlDialect::Postgres => "BYTEA",
        _ => "BINARY(25)",
    }
}

/// 校验任务表、索引与审计列是否齐全；已有审计列缺失或类型与配置不符时返回 `SchemaMismatch`，调用方不得再执行任何 DDL。
pub(super) async fn is_complete(
    database: &impl ConnectionTrait,
    driver: &dyn Driver,
    kind: ActorIdKind,
    tables: &TaskTables,
) -> Result<bool, TaskStoreError> {
    check_audit_columns(database, driver, kind, tables).await?;
    objects_complete(
        database,
        driver,
        &tables.audited_tables(),
        super::indexes(tables),
    )
    .await
}

pub(in crate::task::storage::sql) async fn objects_complete<'a>(
    database: &impl ConnectionTrait,
    driver: &dyn Driver,
    table_names: &[&str],
    indexes: impl Iterator<Item = (&'a str, super::Index)>,
) -> Result<bool, TaskStoreError> {
    let indexes: Vec<_> = indexes
        .filter(|(_, index)| super::builds(driver, index))
        .collect();
    for (table, index) in indexes.iter().filter(|(_, index)| index.unique) {
        super::unique::verify(database, table, index).await?;
    }
    let indexes: Vec<_> = indexes
        .into_iter()
        .map(|(table, index)| format!("('{table}', '{}')", index.name))
        .collect();
    let expected = (table_names.len() + indexes.len()) as i64;
    let tables_sql = quoted(table_names);
    let indexes_sql = if indexes.is_empty() {
        "('','')".to_owned()
    } else {
        indexes.join(", ")
    };
    let query = Query::select()
        .expr_as(
            Expr::cust(format!("({})", driver.catalog(&tables_sql, &indexes_sql))),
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
    Ok(count == expected)
}

async fn check_audit_columns(
    database: &impl ConnectionTrait,
    driver: &dyn Driver,
    kind: ActorIdKind,
    tables: &TaskTables,
) -> Result<(), TaskStoreError> {
    let probed: Vec<&str> = AUDIT_COLUMNS.into_iter().chain(["namespace"]).collect();
    let audited = tables.audited_tables();
    let statement = Statement::from_string(
        database.get_database_backend(),
        driver.columns(&audited, &probed),
    );
    let mut found = HashMap::new();
    for row in database
        .query_all_raw(statement)
        .await
        .map_err(crate::task::storage::backend::unavailable)?
    {
        let text = |column| {
            row.try_get::<String>("", column)
                .map_err(crate::task::storage::backend::unavailable)
        };
        found.insert(
            (text("table_name")?, text("column_name")?),
            text("column_type")?,
        );
    }
    let dialect = driver.dialect().audit;
    for table in audited {
        let key = |column: &str| (table.to_owned(), column.to_owned());
        if !found.contains_key(&key("namespace")) {
            continue;
        }
        for column in AUDIT_COLUMNS {
            let expected = reported_type(dialect, &declared_type(dialect, kind, column));
            match found.get(&key(column)) {
                None => {
                    tracing::error!(
                        table,
                        column,
                        expected = %expected,
                        "task storage table is missing required audit column"
                    );
                    return Err(TaskStoreError::SchemaMismatch);
                }
                Some(actual) if actual.eq_ignore_ascii_case(&expected) => {}
                Some(actual) => {
                    tracing::error!(
                        table,
                        column,
                        actual = %actual,
                        expected = %expected,
                        "task storage audit column type does not match the configured actor id kind"
                    );
                    return Err(TaskStoreError::SchemaMismatch);
                }
            }
        }
    }
    Ok(())
}

fn declared_type(dialect: SqlDialect, kind: ActorIdKind, column: &str) -> String {
    if column.ends_with("_at") {
        timestamp_type(dialect).to_owned()
    } else if column.ends_with("_by_id") {
        actor_id_type(dialect, kind)
    } else {
        format!("VARCHAR({})", kxed_core::audit::MAX_ACTOR_TYPE_BYTES)
    }
}

/// PostgreSQL 的 `format_type` 报告规范名，其余数据库报告声明时的写法。
fn reported_type(dialect: SqlDialect, declared: &str) -> String {
    let declared = declared.to_ascii_lowercase();
    if dialect != SqlDialect::Postgres {
        return declared;
    }
    if let Some(precision) = declared.strip_prefix("timestamptz") {
        return format!("timestamp{precision} with time zone");
    }
    match declared.strip_prefix("varchar") {
        Some(length) => format!("character varying{length}"),
        None => declared,
    }
}
