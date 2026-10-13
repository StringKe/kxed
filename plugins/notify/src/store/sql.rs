use crate::NotifyError;
use kxed_plugin_seaorm::sea_orm::{
    DatabaseConnection, DatabaseTransaction, DbBackend, DbErr, QueryResult, Statement,
    TransactionTrait, Value,
};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// 时间列都是应用时钟的 Unix 毫秒：各方言的时间类型与 `now()` 写法不同，
/// 租约比较只要求进程间时钟偏差远小于租约时长。
pub(crate) fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, millis)
}

pub(crate) fn millis(duration: Duration) -> i64 {
    i64::try_from(duration.as_millis()).unwrap_or(i64::MAX)
}

/// 语句统一用 `?` 书写，PostgreSQL 在这里改写为 `$n`；本 crate 语句的字面量里没有问号。
pub(crate) fn statement(backend: DbBackend, sql: &str, values: Vec<Value>) -> Statement {
    if backend != DbBackend::Postgres {
        return Statement::from_sql_and_values(backend, sql, values);
    }
    let mut text = String::with_capacity(sql.len() + 16);
    let mut position = 0_usize;
    for character in sql.chars() {
        if character == '?' {
            position += 1;
            text.push('$');
            text.push_str(&position.to_string());
        } else {
            text.push(character);
        }
    }
    Statement::from_sql_and_values(backend, text, values)
}

pub(crate) fn placeholders(count: usize) -> String {
    vec!["?"; count].join(", ")
}

pub(crate) fn failed(operation: &'static str) -> impl Fn(DbErr) -> NotifyError {
    move |error| NotifyError::database(operation, &error)
}

pub(crate) fn int(row: &QueryResult, index: usize) -> Result<i64, NotifyError> {
    row.try_get_by_index::<i64>(index)
        .map_err(|error| NotifyError::database("notify row decoding", &error))
}

pub(crate) fn int32(row: &QueryResult, index: usize) -> Result<i64, NotifyError> {
    row.try_get_by_index::<i32>(index)
        .map(i64::from)
        .map_err(|error| NotifyError::database("notify row decoding", &error))
}

pub(crate) fn optional_int(row: &QueryResult, index: usize) -> Result<Option<i64>, NotifyError> {
    row.try_get_by_index::<Option<i64>>(index)
        .map_err(|error| NotifyError::database("notify row decoding", &error))
}

pub(crate) fn text(row: &QueryResult, index: usize) -> Result<String, NotifyError> {
    row.try_get_by_index::<String>(index)
        .map_err(|error| NotifyError::database("notify row decoding", &error))
}

pub(crate) fn count(row: Option<QueryResult>) -> Result<u64, NotifyError> {
    let count = match row {
        Some(row) => int(&row, 0)?,
        None => 0,
    };
    Ok(u64::try_from(count).unwrap_or_default())
}

/// 列宽固定，原因文本按字符边界截断，避免写入失败让整批卡在 outbox。
pub(crate) fn bounded(message: &str, limit: usize) -> String {
    if message.len() <= limit {
        return message.to_owned();
    }
    message[..message.floor_char_boundary(limit)].to_owned()
}

/// sqlx 在 BEGIN 回复前被取消时连接会带着服务器端事务回池；独立任务让 BEGIN 总能完成，
/// 调用方已离开时事务随任务结束回滚。
pub(crate) async fn begin(db: &DatabaseConnection) -> Result<DatabaseTransaction, NotifyError> {
    let db = db.clone();
    match tokio::spawn(async move { db.begin().await }).await {
        Ok(begun) => begun.map_err(failed("notify begin")),
        Err(error) if error.is_panic() => std::panic::resume_unwind(error.into_panic()),
        Err(_) => Err(NotifyError::Unavailable),
    }
}
