use crate::auth::{AuthError, AuthSessionInfo, StoredAuthSession, UnavailableCause};
use kxed_core::audit::{SqlDialect, MYSQL_VERSION_QUERY};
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

/// `expires_at` 列保存绝对到期与闲置到期中较早者，清理沿 `(namespace, expires_at)` 索引范围扫描；绝对到期以 body 为准。
pub(super) fn inactive_at(info: &AuthSessionInfo, last_seen_at: i64) -> i64 {
    if info.idle_secs == 0 {
        info.expires_at
    } else {
        Ord::min(
            info.expires_at,
            last_seen_at.saturating_add(info.idle_secs as i64),
        )
    }
}

pub(super) fn decode(row: QueryResult) -> Result<StoredAuthSession, AuthError> {
    let body: String = row.try_get("", "body").map_err(unavailable)?;
    let id: String = row.try_get("", "id").map_err(unavailable)?;
    let mut record = StoredAuthSession::decode_body(&body, &id)?;
    record.info.last_seen_at = row.try_get("", "last_seen_at").map_err(unavailable)?;
    record.cookie_id = row.try_get("", "cookie_id").map_err(unavailable)?;
    Ok(record)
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
