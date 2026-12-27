//! 官方插件 SQL 后端共享的占位符改写、取消安全事务与 DDL 辅助。

use crate::seaorm::SqlDialect;
use crate::seaorm::sea_orm::{
    ConnectionTrait, DatabaseConnection, DatabaseTransaction, DbBackend, DbErr, Statement,
    TransactionTrait, Value,
};

#[cfg(any(
    feature = "auth",
    feature = "cache-sql",
    feature = "notify",
    feature = "domain-events-sql",
    feature = "reliable-push-sql",
    feature = "rollups",
    feature = "search",
    feature = "session",
    feature = "state-machine",
    feature = "webhook-sql",
))]
#[cfg_attr(
    not(any(feature = "auth", feature = "cache-sql", feature = "notify")),
    allow(dead_code)
)]
pub(crate) mod indexes;

#[allow(dead_code)]
pub(crate) mod comments;

pub(crate) async fn schema_name(db: &impl ConnectionTrait) -> Result<String, DbErr> {
    if db.get_database_backend() == DbBackend::Sqlite {
        return Ok("main".into());
    }
    db.query_one_raw(Statement::from_string(
        db.get_database_backend(),
        "SELECT pg_catalog.quote_ident(current_schema())",
    ))
    .await?
    .ok_or_else(|| DbErr::RecordNotFound("current schema".into()))?
    .try_get_by_index(0)
}

/// 语句统一用 `?` 书写，PostgreSQL 在这里改写为 `$1, $2, ...`；调用方字面量不含问号。
#[allow(dead_code)]
pub fn statement(backend: DbBackend, sql: &str, values: Vec<Value>) -> Statement {
    if backend != DbBackend::Postgres {
        return Statement::from_sql_and_values(backend, sql, values);
    }
    let mut text = String::with_capacity(sql.len() + 16);
    let mut position = 0_usize;
    for ch in sql.chars() {
        if ch == '?' {
            position += 1;
            text.push('$');
            text.push_str(&position.to_string());
        } else {
            text.push(ch);
        }
    }
    Statement::from_sql_and_values(backend, text, values)
}

#[allow(dead_code)]
pub(crate) fn placeholder(backend: DbBackend, index: usize) -> String {
    match backend {
        DbBackend::Postgres => format!("${index}"),
        _ => "?".to_owned(),
    }
}

#[allow(dead_code)]
pub(crate) fn placeholders(count: usize) -> String {
    vec!["?"; count].join(", ")
}

/// 列宽固定，原因文本按字符边界截断，避免写入失败让整批卡在 outbox。
#[allow(dead_code)]
pub(crate) fn bounded_text(message: &str, limit: usize) -> String {
    if message.len() <= limit {
        return message.to_owned();
    }
    message[..message.floor_char_boundary(limit)].to_owned()
}

/// MySQL / TiDB 内部表统一的建表选项（与 `kxed_core::audit::MYSQL_TABLE_OPTIONS` 同一常量）。
#[allow(dead_code)]
pub(crate) const MYSQL_OPTIONS: &str = kxed_core::audit::MYSQL_TABLE_OPTIONS;

/// 各方言雪花主键列定义与建表选项。
#[allow(dead_code)]
pub(crate) fn snowflake_pk(dialect: SqlDialect) -> (&'static str, &'static str) {
    (dialect.snowflake_pk(), dialect.table_options())
}

/// 各方言建表尾缀选项（MySQL/TiDB 为 [`MYSQL_OPTIONS`]，PostgreSQL/SQLite 为空串）。
#[allow(dead_code)]
pub(crate) const fn table_options(dialect: SqlDialect) -> &'static str {
    dialect.table_options()
}

#[allow(dead_code)]
pub(crate) async fn execute_statements(
    connection: &impl ConnectionTrait,
    statements: &[String],
) -> Result<(), DbErr> {
    for sql in statements {
        connection.execute_unprepared(sql).await?;
    }
    Ok(())
}

use kxed_core::plugin::{PluginResult, PluginStopToken};
use std::future::Future;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

/// 周期性重读数据库快照：连续失败仅首次记录告警、恢复时记一条信息日志，停机时立即中止挂起查询。
#[allow(dead_code)]
pub(crate) async fn run_reload_loop<F, Fut, E>(
    reload: F,
    interval: Duration,
    stop: PluginStopToken,
    mut on_recovered: impl FnMut(),
    mut on_failed: impl FnMut(&E),
) -> PluginResult
where
    F: Fn() -> Fut,
    Fut: Future<Output = Result<(), E>>,
{
    let failing = AtomicBool::new(false);
    loop {
        tokio::select! {
            () = stop.cancelled() => return Ok(()),
            () = tokio::time::sleep(interval) => {}
        }
        let reloaded = tokio::select! {
            () = stop.cancelled() => return Ok(()),
            reloaded = reload() => reloaded,
        };
        match reloaded {
            Ok(()) if failing.swap(false, Ordering::Relaxed) => on_recovered(),
            Ok(()) => {}
            Err(error) if !failing.swap(true, Ordering::Relaxed) => on_failed(&error),
            Err(_) => {}
        }
    }
}

/// sqlx 在 BEGIN 回复前被取消时连接会带着服务器端事务回池；独立任务让 BEGIN 总能完成，调用方已离开时事务随任务结束回滚。
#[allow(dead_code)]
pub(crate) async fn begin_cancel_safe<E>(
    db: &DatabaseConnection,
    on_db_err: impl FnOnce(DbErr) -> E,
    on_cancelled: impl FnOnce() -> E,
) -> Result<DatabaseTransaction, E> {
    let db = db.clone();
    match tokio::spawn(async move { db.begin().await }).await {
        Ok(begun) => begun.map_err(on_db_err),
        Err(error) if error.is_panic() => std::panic::resume_unwind(error.into_panic()),
        Err(_) => Err(on_cancelled()),
    }
}

#[cfg(all(
    test,
    feature = "seaorm-mysql",
    feature = "auth-sql",
    feature = "auth-oauth",
    feature = "domain-events-sql",
    feature = "state-machine-sql",
    feature = "seaorm-migration",
))]
mod comments_tests;
