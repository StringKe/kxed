use crate::auth::{AuthError, AuthSessionInfo, StoredAuthSession, UnavailableCause};
use kxed_core::audit::{MYSQL_VERSION_QUERY, SqlDialect};
use sea_orm::sea_query::{Cond, Expr, ExprTrait};
use sea_orm::{
    ConnectionTrait, DatabaseConnection, DatabaseTransaction, DbBackend, QueryResult, Statement,
    TransactionOptions, TransactionTrait,
};

/// SeaORM 对 TiDB 也报告 `DbBackend::MySql`，只能从服务端版本串区分。
pub(super) async fn dialect(database: &impl ConnectionTrait) -> Result<SqlDialect, AuthError> {
    match database.get_database_backend() {
        DbBackend::Postgres => Ok(SqlDialect::Postgres),
        DbBackend::Sqlite => Ok(SqlDialect::Sqlite),
        DbBackend::MySql => {
            let statement = Statement::from_string(DbBackend::MySql, MYSQL_VERSION_QUERY);
            let row = database
                .query_one_raw(statement)
                .await
                .map_err(unavailable)?
                .ok_or_else(|| {
                    AuthError::unavailable_detailed(
                        UnavailableCause::StoreQuery,
                        "version returned no row",
                    )
                })?;
            let version: String = row.try_get("", "version").map_err(unavailable)?;
            Ok(SqlDialect::from_mysql_version(&version))
        }
        _ => Err(AuthError::Invalid),
    }
}

/// 未软删除且未过期；软删除记录保留至保留期结束等待清理，不参与认证与列举。
pub(super) fn active(now: i64) -> Cond {
    live(now).add(Expr::col("deleted_at").is_null())
}

pub(super) fn live(now: i64) -> Cond {
    Cond::all().add(Expr::col("expires_at").gt(now)).add(
        Cond::any().add(Expr::col("idle_secs").eq(0_i64)).add(
            Expr::col("last_seen_at")
                .add(Expr::col("idle_secs"))
                .gt(now),
        ),
    )
}

/// `expires_at` 列保存绝对到期与闲置到期中较早者，清理沿 `(namespace, expires_at)` 索引范围扫描；绝对到期以 `absolute_expires_at` 与 body 较早者为准。
pub(super) fn inactive_at(info: &AuthSessionInfo, last_seen_at: i64) -> i64 {
    inactive_at_capped(info, last_seen_at, info.expires_at)
}

/// 计算滑动续期后的下次有效过期时刻（Unix 秒），严格不超过 `absolute_expires_at`。
pub(super) fn inactive_at_capped(
    info: &AuthSessionInfo,
    last_seen_at: i64,
    absolute_expires_at: i64,
) -> i64 {
    let hard_cap = Ord::min(info.expires_at, absolute_expires_at);
    if info.idle_secs == 0 {
        hard_cap
    } else {
        Ord::min(hard_cap, last_seen_at.saturating_add(info.idle_secs as i64))
    }
}

/// 将 Unix 秒时间戳编码为 UTC `OffsetDateTime`（适配 MySQL/TiDB `DATETIME(6)`、PostgreSQL `TIMESTAMPTZ(6)` 与 SQLite `TEXT`）。
pub(super) fn ts_val(unix_secs: i64) -> sea_orm::Value {
    let dt = time::OffsetDateTime::from_unix_timestamp(unix_secs)
        .unwrap_or(time::OffsetDateTime::UNIX_EPOCH);
    sea_orm::Value::from(dt)
}

/// 生成跨命名空间隔离的单设备互斥活跃占位键（纯 ASCII，适配 `ascii_bin` 唯一索引）。
pub(super) fn single_device_key(namespace: &str, subject: &str) -> String {
    format!(
        "{namespace}:{}",
        crate::auth::stateful::token::digest(subject)
    )
}

/// 解码会话记录行，同时返回可选的数据库列 `absolute_expires_at`（存量未回填旧行为 `None`）。
pub(super) fn decode_with_absolute_expiry(
    row: QueryResult,
) -> Result<(StoredAuthSession, Option<i64>), AuthError> {
    let body: String = row.try_get("", "body").map_err(unavailable)?;
    let id: String = row.try_get("", "id").map_err(unavailable)?;
    let mut record = StoredAuthSession::decode_body(&body, &id)?;
    record.info.last_seen_at = row.try_get("", "last_seen_at").map_err(unavailable)?;
    record.cookie_id = row.try_get("", "cookie_id").map_err(unavailable)?;
    let abs_exp: Option<time::OffsetDateTime> =
        row.try_get("", "absolute_expires_at").ok().flatten();
    let abs_unix = abs_exp.map(|dt| dt.unix_timestamp());
    if let Some(abs) = abs_unix {
        record.info.expires_at = Ord::min(record.info.expires_at, abs);
    }
    Ok((record, abs_unix))
}

pub(super) fn unavailable(error: sea_orm::DbErr) -> AuthError {
    AuthError::unavailable_detailed(UnavailableCause::StoreQuery, db_error_cause(&error))
}

/// PostgreSQL 与 MySQL 日志仅输出 `ErrorCause` 分类与错误码以防泄露冲突键值与连接串；SQLite 单个扩展码覆盖多种语句错误且消息仅含表列与约束名，予以附加以便定位。
pub(crate) fn db_error_cause(error: &sea_orm::DbErr) -> String {
    let cause = crate::seaorm::ErrorCause::of(error);
    match (cause.code, sqlite_message(error)) {
        (Some(code), Some(message)) => format!("{} code={code}: {message}", cause.kind),
        (Some(code), None) => format!("{} code={code}", cause.kind),
        (None, _) => cause.kind.to_owned(),
    }
}

/// SQLite 的错误码是不足 5 位的十进制扩展码，SQLSTATE 固定 5 位，与 core 的判定相同。
fn sqlite_message(error: &sea_orm::DbErr) -> Option<String> {
    use sea_orm::{DbErr, RuntimeErr, SqlxError};
    let (DbErr::Conn(RuntimeErr::SqlxError(error))
    | DbErr::Exec(RuntimeErr::SqlxError(error))
    | DbErr::Query(RuntimeErr::SqlxError(error))) = error
    else {
        return None;
    };
    let SqlxError::Database(error) = &**error else {
        return None;
    };
    let code = error.code()?;
    (code.len() < 5 && code.bytes().all(|byte| byte.is_ascii_digit()))
        .then(|| error.message().to_owned())
}

/// 在独立任务中执行 `BEGIN`，防止调用方取消时连接携带未计数的服务端事务归还连接池。
pub(crate) async fn begin_detached(
    database: &DatabaseConnection,
    options: TransactionOptions,
) -> Result<DatabaseTransaction, AuthError> {
    let database = database.clone();
    match tokio::spawn(async move { database.begin_with_options(options).await }).await {
        Ok(begun) => begun.map_err(unavailable),
        Err(error) if error.is_panic() => std::panic::resume_unwind(error.into_panic()),
        Err(_) => Err(AuthError::unavailable_detailed(
            UnavailableCause::StoreQuery,
            "transaction begin task was cancelled",
        )),
    }
}
