use super::AuthStore;
use crate::{
    AuthAudit, AuthError, AuthFuture, AuthSessionInfo, LoginPolicy, RevokeScope, StoredAuthSession,
    UnavailableCause,
};
use kxed_core::audit::{ActorIdKind, SqlDialect, MYSQL_VERSION_QUERY};
use sea_orm::sea_query::{Cond, Expr, ExprTrait, Query, SelectStatement};
use sea_orm::{
    ConnectionTrait, DatabaseConnection, DatabaseConnectionType, DatabaseTransaction, DbBackend,
    QueryResult, Statement, TransactionOptions, TransactionTrait,
};

mod audit;
mod schema;
mod write;

const TABLE: &str = "kxed_auth_records";
const SUBJECTS: &str = "kxed_auth_subjects";
/// 续期写入的预算上限；实际预算再扣到外层期限前 `RENEW_MARGIN`，读取偏慢时已确认的认证也不被拖成超时。
const RENEW_BUDGET: std::time::Duration = std::time::Duration::from_millis(500);
const RENEW_MARGIN: std::time::Duration = std::time::Duration::from_millis(100);
const RENEW_CONCURRENCY: usize = 4;

#[derive(Clone)]
pub struct SqlAuthStore {
    database: DatabaseConnection,
    namespace: String,
    dialect: SqlDialect,
    renewals: std::sync::Arc<tokio::sync::Semaphore>,
}

impl SqlAuthStore {
    /// MySQL 协议连接会查询一次服务端版本，以区分 MySQL 与 TiDB 的建表和写入方言。
    pub async fn new(
        database: DatabaseConnection,
        namespace: impl Into<String>,
    ) -> Result<Self, AuthError> {
        let namespace = namespace.into();
        if namespace.is_empty()
            || namespace.len() > 64
            || !namespace
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
            || matches!(database.inner, DatabaseConnectionType::Disconnected)
        {
            return Err(AuthError::Invalid);
        }
        let dialect = dialect(&database).await?;
        Ok(Self {
            database,
            namespace,
            dialect,
            renewals: std::sync::Arc::new(tokio::sync::Semaphore::new(RENEW_CONCURRENCY)),
        })
    }

    /// 审计 id 列按 `kind` 建表，必须与应用 `audit.actor_id_type` 一致。
    pub async fn migrate(
        database: &DatabaseConnection,
        kind: ActorIdKind,
    ) -> Result<(), AuthError> {
        schema::migrate(database, kind).await
    }

    #[cfg(test)]
    pub(crate) fn dialect(&self) -> SqlDialect {
        self.dialect
    }

    fn scope(&self) -> Cond {
        Cond::all().add(Expr::col("namespace").eq(self.namespace.clone()))
    }

    fn account(&self, subject: &str) -> Cond {
        self.scope()
            .add(Expr::col("account").eq(crate::stateful::token::digest(subject)))
    }

    fn select(&self) -> SelectStatement {
        Query::select()
            .from(TABLE)
            .columns(["id", "body", "last_seen_at", "cookie_id"])
            .cond_where(self.scope())
            .to_owned()
    }

    async fn read(
        &self,
        id: &str,
        now: i64,
        touch: bool,
    ) -> Result<Option<StoredAuthSession>, AuthError> {
        let condition = self.scope().add(Expr::col("id").eq(id)).add(active(now));
        let query = self.select().cond_where(condition.clone()).to_owned();
        let Some(row) = self.database.query_one(&query).await.map_err(unavailable)? else {
            return Ok(None);
        };
        let mut record = decode(row)?;
        // 活动时间按秒记录，同一秒内的重复认证不再写库；更新条件只命中现存记录，并发撤销后不会复活。
        if touch && record.info.last_seen_at < now {
            let query = Query::update()
                .table(TABLE)
                .value("last_seen_at", now)
                .value("expires_at", inactive_at(&record.info, now))
                .cond_where(condition)
                .and_where(Expr::col("last_seen_at").lt(now))
                .to_owned();
            // 超时被丢弃的写入仍占着连接直到归还探测结束；写入在独立 task 里跑完并持有名额，
            // 慢写时至多 RENEW_CONCURRENCY 个连接被续期占住，认证读取仍有连接可用。
            let budget = super::timed::remaining().map_or(RENEW_BUDGET, |remaining| {
                RENEW_BUDGET.min(remaining.saturating_sub(RENEW_MARGIN))
            });
            if budget.is_zero() {
                super::renew::failed("operation deadline leaves no renewal budget");
                return Ok(Some(record));
            }
            let Ok(permit) = self.renewals.clone().try_acquire_owned() else {
                super::renew::failed("renewal concurrency exhausted");
                return Ok(Some(record));
            };
            let database = self.database.clone();
            let write = tokio::spawn(async move {
                let _permit = permit;
                database.execute(&query).await.map(drop)
            });
            match tokio::time::timeout(budget, write).await {
                Ok(Ok(Ok(()))) => record.info.last_seen_at = now,
                Ok(Ok(Err(error))) => super::renew::failed(db_error_kind(&error)),
                Ok(Err(_)) => super::renew::failed("renewal task did not finish"),
                Err(_) => super::renew::failed(format_args!("exceeded {budget:?}")),
            }
        }
        Ok(Some(record))
    }

    async fn list_records(
        &self,
        subject: &str,
        now: i64,
    ) -> Result<Vec<StoredAuthSession>, AuthError> {
        let query = self
            .select()
            .cond_where(self.account(subject))
            .cond_where(active(now))
            .limit(1_025)
            .to_owned();
        let rows = self.database.query_all(&query).await.map_err(unavailable)?;
        if rows.len() > 1_024 {
            return Err(AuthError::Capacity);
        }
        rows.into_iter().map(decode).collect()
    }
}

/// SeaORM 对 TiDB 也报告 `DbBackend::MySql`，只能从服务端版本串区分。
async fn dialect(database: &impl ConnectionTrait) -> Result<SqlDialect, AuthError> {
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
                    AuthError::unavailable_by(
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

/// 未撤销且未过期；撤销后软删除的记录保留到清理，但不再被认证或列出。
fn active(now: i64) -> Cond {
    live(now).add(Expr::col("deleted_at").is_null())
}

fn live(now: i64) -> Cond {
    Cond::all().add(Expr::col("expires_at").gt(now)).add(
        Cond::any().add(Expr::col("idle_seconds").eq(0_i64)).add(
            Expr::col("last_seen_at")
                .add(Expr::col("idle_seconds"))
                .gt(now),
        ),
    )
}

/// `expires_at` 列保存绝对到期与闲置到期中较早者，清理沿 `(namespace, expires_at)` 索引范围扫描；绝对到期以 body 为准。
fn inactive_at(info: &AuthSessionInfo, last_seen_at: i64) -> i64 {
    if info.idle_seconds == 0 {
        info.expires_at
    } else {
        Ord::min(
            info.expires_at,
            last_seen_at.saturating_add(info.idle_seconds as i64),
        )
    }
}

fn decode(row: QueryResult) -> Result<StoredAuthSession, AuthError> {
    let body: String = row.try_get("", "body").map_err(unavailable)?;
    if body.len() > 32_768 {
        return Err(corrupt("body exceeds 32768 bytes"));
    }
    let mut record: StoredAuthSession =
        serde_json::from_str(&body).map_err(|_| corrupt("body is not a session record"))?;
    let id: String = row.try_get("", "id").map_err(unavailable)?;
    if record.info.id != id
        || record.info.subject != record.principal.subject
        || record.info.tenant != record.principal.tenant
    {
        return Err(corrupt("body does not match its row"));
    }
    record.info.last_seen_at = row.try_get("", "last_seen_at").map_err(unavailable)?;
    record.cookie_id = row.try_get("", "cookie_id").map_err(unavailable)?;
    Ok(record)
}

fn unavailable(error: sea_orm::DbErr) -> AuthError {
    AuthError::unavailable_by(UnavailableCause::StoreQuery, db_error_kind(&error))
}

/// 驱动错误文本会带出 SQL 片段、约束冲突的键值与连接地址，日志只写这里的类别。
pub(crate) fn db_error_kind(error: &sea_orm::DbErr) -> &'static str {
    use sea_orm::{ConnAcquireErr, DbErr, SqlErr};
    match error.sql_err() {
        Some(SqlErr::UniqueConstraintViolation(_)) => return "unique_violation",
        Some(SqlErr::ForeignKeyConstraintViolation(_)) => return "foreign_key_violation",
        _ => {}
    }
    match error {
        DbErr::ConnectionAcquire(ConnAcquireErr::Timeout) => "pool_timeout",
        DbErr::ConnectionAcquire(_) => "pool_closed",
        DbErr::Conn(_) => "connection",
        DbErr::Exec(_) => "execute",
        DbErr::Query(_) => "query",
        DbErr::TryIntoErr { .. } | DbErr::Type(_) | DbErr::Json(_) => "decode",
        DbErr::RecordNotFound(_) => "record_not_found",
        _ => "other",
    }
}

/// sqlx 在 BEGIN 回复前被取消时不计事务深度，连接带着服务器端事务回池：MySQL 之后的读停在旧快照，写不提交。
/// 独立任务让 BEGIN 总能完成，调用方已离开时事务随任务结束排队回滚。
async fn begin_detached(
    database: &DatabaseConnection,
    options: TransactionOptions,
) -> Result<DatabaseTransaction, AuthError> {
    let database = database.clone();
    match tokio::spawn(async move { database.begin_with_options(options).await }).await {
        Ok(begun) => begun.map_err(unavailable),
        Err(error) if error.is_panic() => std::panic::resume_unwind(error.into_panic()),
        Err(_) => Err(AuthError::unavailable_by(
            UnavailableCause::StoreQuery,
            "transaction begin task was cancelled",
        )),
    }
}

// 记录体里有 token 摘要与主体信息，只记录损坏的类别，不输出内容。
fn corrupt(reason: &'static str) -> AuthError {
    AuthError::unavailable_by(UnavailableCause::StoreCorrupt, reason)
}

impl AuthStore for SqlAuthStore {
    fn health(&self) -> AuthFuture<'_, ()> {
        Box::pin(async move {
            let query = self
                .select()
                .columns(kxed_core::audit::AUDIT_COLUMNS)
                .limit(1)
                .to_owned();
            // 只核对列类型、不解析 body：单条坏记录由读到它的认证报 store_corrupt，不让整个存储判为不可用。
            if let Some(row) = self.database.query_one(&query).await.map_err(unavailable)? {
                row.try_get::<String>("", "id").map_err(unavailable)?;
                row.try_get::<String>("", "body").map_err(unavailable)?;
                row.try_get::<i64>("", "last_seen_at")
                    .map_err(unavailable)?;
                row.try_get::<Option<String>>("", "cookie_id")
                    .map_err(unavailable)?;
            }
            let query = Query::select()
                .from(SUBJECTS)
                .column("account")
                .columns(kxed_core::audit::AUDIT_COLUMNS)
                .cond_where(self.scope())
                .limit(1)
                .to_owned();
            self.database.query_one(&query).await.map_err(unavailable)?;
            Ok(())
        })
    }

    fn issue<'a>(
        &'a self,
        session: StoredAuthSession,
        policy: LoginPolicy,
        limit: usize,
        audit: &'a AuthAudit,
    ) -> AuthFuture<'a, ()> {
        Box::pin(self.insert(session, policy, limit, audit))
    }
    fn replace<'a>(
        &'a self,
        current: &'a str,
        session: StoredAuthSession,
        audit: &'a AuthAudit,
    ) -> AuthFuture<'a, bool> {
        Box::pin(self.swap(current, session, audit))
    }
    fn rebind<'a>(
        &'a self,
        id: &'a str,
        from: &'a str,
        to: &'a str,
        now: i64,
    ) -> AuthFuture<'a, bool> {
        Box::pin(self.move_cookie(id, from, to, now))
    }
    fn load<'a>(
        &'a self,
        id: &'a str,
        now: i64,
        touch: bool,
    ) -> AuthFuture<'a, Option<StoredAuthSession>> {
        Box::pin(self.read(id, now, touch))
    }
    fn list<'a>(&'a self, subject: &'a str, now: i64) -> AuthFuture<'a, Vec<StoredAuthSession>> {
        Box::pin(self.list_records(subject, now))
    }
    fn revoke<'a>(
        &'a self,
        subject: &'a str,
        scope: RevokeScope,
        audit: &'a AuthAudit,
    ) -> AuthFuture<'a, u64> {
        Box::pin(self.remove(subject, scope, audit))
    }
    fn prune(&self, now: i64, limit: usize) -> AuthFuture<'_, u64> {
        Box::pin(self.prune_records(now, limit))
    }
}
