use super::decode::raw_row;
use crate::analytics::guard::read_only_statement;
use crate::condition::sql_value;
use crate::{AnalyticsRows, ColumnMeta, ColumnRole, RawQuery, SearchError, MAX_ANALYTICS_ROWS};
use futures_util::{StreamExt, TryStreamExt};
use kxed_plugin_seaorm::sea_orm::{
    AccessMode, ConnectionTrait, DatabaseConnection, DatabaseTransaction, DbBackend, DbErr,
    QueryResult, Statement, StreamTrait, TransactionTrait,
};
use kxed_plugin_seaorm::SqlDialect;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::sync::Arc;

const CURSOR: &str = "kxed_raw";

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
    let backend = db.get_database_backend();
    let params = query.params().iter().map(sql_value);
    let fetch = limit as usize + 1;
    let rows = match dialect {
        SqlDialect::Postgres => {
            // SQLx 按语句文本缓存 `FETCH` 的列描述：文本带上查询的哈希，不同查询不共用缓存项。
            let mut hasher = DefaultHasher::new();
            sql.hash(&mut hasher);
            let next = format!(
                "FETCH FORWARD {fetch} FROM {CURSOR} /* {:016x} */",
                hasher.finish()
            );
            let declare = format!("DECLARE {CURSOR} NO SCROLL CURSOR FOR {sql}");
            let declare = Statement::from_sql_and_values(backend, declare, params);
            let transaction = begin(db).await?;
            let rows = cursor_rows(&transaction, declare, next).await;
            end(transaction).await?;
            rows?
        }
        SqlDialect::MySql => {
            let statement = Statement::from_sql_and_values(backend, sql, params);
            let transaction = begin(db).await?;
            let rows = first_rows(&transaction, statement, fetch).await;
            // 截断时剩余结果还没读完，ROLLBACK 要先收完它们；丢弃事务后由连接池的归还检查在期限内回滚或硬关闭连接。
            if rows.as_ref().is_ok_and(|rows| rows.len() == fetch) {
                drop(transaction);
            } else {
                end(transaction).await?;
            }
            rows?
        }
        SqlDialect::TiDb | SqlDialect::Sqlite => {
            let statement = Statement::from_sql_and_values(backend, sql, params);
            first_rows(&*db, statement, fetch).await?
        }
    };
    decode(rows, limit as usize)
}

async fn begin(db: Arc<DatabaseConnection>) -> Result<DatabaseTransaction, SearchError> {
    begin_read_only(db)
        .await
        .map_err(|error| SearchError::database("raw read-only begin", &error))
}

async fn end(transaction: DatabaseTransaction) -> Result<(), SearchError> {
    transaction
        .rollback()
        .await
        .map_err(|error| SearchError::database("raw read-only end", &error))
}

/// 服务端游标只产出 `limit + 1` 行，ROLLBACK 不必等语句跑完。
async fn cursor_rows(
    transaction: &DatabaseTransaction,
    declare: Statement,
    next: String,
) -> Result<Vec<QueryResult>, SearchError> {
    transaction
        .execute_raw(declare)
        .await
        .map_err(|error| SearchError::database("raw query", &error))?;
    transaction
        .query_all_raw(Statement::from_string(DbBackend::Postgres, next))
        .await
        .map_err(|error| SearchError::database("raw query", &error))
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
