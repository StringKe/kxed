use super::decode::raw_row;
use crate::analytics::guard::read_only_statement;
use crate::analytics::{AnalyticsRows, ColumnMeta, ColumnRole, MAX_ANALYTICS_ROWS, RawQuery};
use crate::seaorm::sea_orm::{
    AccessMode, ConnectionTrait, DatabaseConnection, DatabaseTransaction, DbBackend, DbErr,
    QueryResult, Statement, StreamTrait, TransactionTrait,
};
use crate::seaorm::{ErrorCause, SqlDialect};
use crate::search::SearchError;
use crate::search::condition::sql_value;
use futures_util::{StreamExt, TryStreamExt};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::sync::Arc;

const CURSOR: &str = "kxed_raw";

/// PostgreSQL 与 MySQL 在只读事务里执行；TiDB 拒绝 `SET TRANSACTION READ ONLY`，SQLite 不支持事务访问模式，这两种只有词法预检。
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
            let rows = cursor_rows(&transaction, declare, next)
                .await
                .map_err(read_only_rejection);
            end(transaction).await?;
            rows?
        }
        SqlDialect::MySql => {
            let statement = Statement::from_sql_and_values(backend, sql, params);
            let transaction = begin(db).await?;
            let rows = first_rows(&transaction, statement, fetch)
                .await
                .map_err(read_only_rejection);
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
            first_rows(&*db, statement, fetch)
                .await
                .map_err(|error| SearchError::database("raw query", &error))?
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

/// 只读事务内的写入被拒（PG 与 MySQL 的 SQLSTATE 都是 `25006`）是语句本身的问题；同一错误码出现在 BEGIN 阶段时仍按只读节点处理，由 `begin` 归为不可用。
fn read_only_rejection(error: DbErr) -> SearchError {
    if ErrorCause::of(&error).code.as_deref() == Some("25006") {
        return SearchError::invalid("raw SQL must not write in the read-only transaction");
    }
    SearchError::database("raw query", &error)
}

/// 服务端游标只产出 `limit + 1` 行，ROLLBACK 不必等语句跑完。
async fn cursor_rows(
    transaction: &DatabaseTransaction,
    declare: Statement,
    next: String,
) -> Result<Vec<QueryResult>, DbErr> {
    transaction.execute_raw(declare).await?;
    transaction
        .query_all_raw(Statement::from_string(DbBackend::Postgres, next))
        .await
}

/// 只读取 `limit + 1` 行判断截断，语句没写 `LIMIT` 时其余结果不进入进程内存。
async fn first_rows(
    connection: &impl StreamTrait,
    statement: Statement,
    fetch: usize,
) -> Result<Vec<QueryResult>, DbErr> {
    let stream = connection.stream_raw(statement).await?;
    stream.take(fetch).try_collect().await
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

/// sqlx 在 BEGIN 回复前被取消时不计事务深度，连接带着服务器端事务回池；独立任务让 BEGIN 总能完成，调用方已离开时事务随任务结束排队回滚。
/// 仅在 PostgreSQL 与普通 MySQL 路径调用（调用方已排除 TiDB 与 SQLite），不传隔离级别。
#[allow(clippy::disallowed_methods)]
async fn begin_read_only(db: Arc<DatabaseConnection>) -> Result<DatabaseTransaction, DbErr> {
    let begin = async move { db.begin_with_config(None, Some(AccessMode::ReadOnly)).await };
    match tokio::spawn(begin).await {
        Ok(begun) => begun,
        Err(error) if error.is_panic() => std::panic::resume_unwind(error.into_panic()),
        Err(error) => Err(DbErr::Custom(error.to_string())),
    }
}
