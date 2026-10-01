use super::decode::raw_row;
use crate::analytics::guard::read_only_statement;
use crate::condition::sql_value;
use crate::{AnalyticsRows, ColumnMeta, ColumnRole, RawQuery, SearchError, MAX_ANALYTICS_ROWS};
use futures_util::{StreamExt, TryStreamExt};
use kxed_plugin_seaorm::sea_orm::{
    AccessMode, DatabaseConnection, DatabaseTransaction, DbErr, QueryResult, Statement,
    StreamTrait, TransactionTrait,
};
use kxed_plugin_seaorm::SqlDialect;
use std::sync::Arc;

/// PostgreSQL 与 MySQL 在只读事务里执行；TiDB 拒绝 `SET TRANSACTION READ ONLY`，
/// SQLite 不支持事务访问模式，这两种只有词法预检。
pub(super) async fn execute(
    db: Arc<DatabaseConnection>,
    dialect: SqlDialect,
    query: &RawQuery,
) -> Result<AnalyticsRows, SearchError> {
    let limit = query.row_limit();
    if limit == 0 || limit > MAX_ANALYTICS_ROWS {
        return Err(SearchError::invalid(format!(
            "raw limit must be between 1 and {MAX_ANALYTICS_ROWS}"
        )));
    }
    let sql = read_only_statement(query.sql(), dialect)?;
    let statement = Statement::from_sql_and_values(
        db.get_database_backend(),
        sql,
        query.params().iter().map(sql_value),
    );
    let fetch = limit as usize + 1;
    let rows = match dialect {
        SqlDialect::Postgres | SqlDialect::MySql => {
            let transaction = begin_read_only(db)
                .await
                .map_err(|error| SearchError::database("raw read-only begin", &error))?;
            let rows = first_rows(&transaction, statement, fetch).await;
            transaction
                .rollback()
                .await
                .map_err(|error| SearchError::database("raw read-only end", &error))?;
            rows?
        }
        SqlDialect::TiDb | SqlDialect::Sqlite => first_rows(&*db, statement, fetch).await?,
    };
    decode(rows, limit as usize)
}

/// 只读取 `limit + 1` 行判断截断，语句没写 `LIMIT` 时其余结果不进入进程内存。
async fn first_rows(
    connection: &impl StreamTrait,
    statement: Statement,
    fetch: usize,
) -> Result<Vec<QueryResult>, SearchError> {
    let stream = connection
        .stream_raw(statement)
        .await
        .map_err(|error| SearchError::database("raw query", &error))?;
    stream
        .take(fetch)
        .try_collect()
        .await
        .map_err(|error| SearchError::database("raw query", &error))
}

fn decode(rows: Vec<QueryResult>, limit: usize) -> Result<AnalyticsRows, SearchError> {
    let names = rows
        .first()
        .map(QueryResult::column_names)
        .unwrap_or_default();
    let truncated = rows.len() > limit;
    let values = rows
        .iter()
        .take(limit)
        .map(|row| raw_row(row, &names))
        .collect::<Result<Vec<_>, _>>()
        .map_err(|error| SearchError::database("raw row decoding", &error))?;
    Ok(AnalyticsRows {
        columns: names
            .into_iter()
            .map(|name| ColumnMeta {
                name,
                role: ColumnRole::Raw,
            })
            .collect(),
        rows: values,
        truncated,
    })
}

/// sqlx 在 BEGIN 回复前被取消时不计事务深度，连接带着服务器端事务回池；
/// 独立任务让 BEGIN 总能完成，调用方已离开时事务随任务结束排队回滚。
async fn begin_read_only(db: Arc<DatabaseConnection>) -> Result<DatabaseTransaction, DbErr> {
    let begin = async move { db.begin_with_config(None, Some(AccessMode::ReadOnly)).await };
    match tokio::spawn(begin).await {
        Ok(begun) => begun,
        Err(error) if error.is_panic() => std::panic::resume_unwind(error.into_panic()),
        Err(error) => Err(DbErr::Custom(error.to_string())),
    }
}
