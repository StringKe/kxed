use super::AuthStore;
use crate::{
    AuthAudit, AuthError, AuthSessionInfo, LoginPolicy, RevokeScope, StoredAuthSession,
    UnavailableCause,
};
use kxed_core::audit::{ActorIdKind, SqlDialect, MYSQL_VERSION_QUERY};
use sea_orm::sea_query::{Cond, Expr, ExprTrait, Query, SelectStatement};
use sea_orm::{
    ConnectionTrait, DatabaseConnection, DatabaseConnectionType, DatabaseTransaction, DbBackend,
    QueryResult, Statement, TransactionOptions, TransactionTrait,
};

mod audit;
mod health;
mod locality;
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
    probe: Option<DatabaseConnection>,
    namespace: String,
    dialect: SqlDialect,
    process_local: bool,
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
        let process_local = locality::in_memory(&database).await?;
        Ok(Self {
            probe: health::probe_pool(&database),
            database,
            namespace,
            dialect,
            process_local,
            renewals: std::sync::Arc::new(tokio::sync::Semaphore::new(RENEW_CONCURRENCY)),
        })
    }

    /// 审计 id 列按 `kind` 建表，必须与应用 `audit.actor_id_type` 一致。
    pub async fn migrate(
        database: &DatabaseConnection,
        kind: ActorIdKind,
    ) -> Result<(), AuthError> {
        schema::migrate(database, kind)
            .await
            .map_err(schema::MigrateError::into_auth)
    }

    /// 同 `migrate`，结构不符时错误文本点名表与列，供启动失败信息使用。
    pub(crate) async fn migrate_explained(
        database: &DatabaseConnection,
        kind: ActorIdKind,
    ) -> Result<(), schema::MigrateError> {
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
                Ok(Ok(Err(error))) => super::renew::failed(db_error_cause(&error)),
                Ok(Err(_)) => super::renew::failed("renewal task did not finish"),
                Err(_) => super::renew::failed(format_args!("exceeded {} ms", budget.as_millis())),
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

/// 未撤销且未过期；撤销后软删除的记录保留到清理，但不再被认证或列出。
fn active(now: i64) -> Cond {
    live(now).add(Expr::col("deleted_at").is_null())
}

fn live(now: i64) -> Cond {
    Cond::all().add(Expr::col("expires_at").gt(now)).add(
        Cond::any().add(Expr::col("idle_secs").eq(0_i64)).add(
            Expr::col("last_seen_at")
                .add(Expr::col("idle_secs"))
                .gt(now),
        ),
    )
}

/// `expires_at` 列保存绝对到期与闲置到期中较早者，清理沿 `(namespace, expires_at)` 索引范围扫描；绝对到期以 body 为准。
fn inactive_at(info: &AuthSessionInfo, last_seen_at: i64) -> i64 {
    if info.idle_secs == 0 {
        info.expires_at
    } else {
        Ord::min(
            info.expires_at,
            last_seen_at.saturating_add(info.idle_secs as i64),
        )
    }
}

fn decode(row: QueryResult) -> Result<StoredAuthSession, AuthError> {
    let body: String = row.try_get("", "body").map_err(unavailable)?;
    let id: String = row.try_get("", "id").map_err(unavailable)?;
    let mut record = StoredAuthSession::decode_body(&body, &id)?;
    record.info.last_seen_at = row.try_get("", "last_seen_at").map_err(unavailable)?;
    record.cookie_id = row.try_get("", "cookie_id").map_err(unavailable)?;
    Ok(record)
}

fn unavailable(error: sea_orm::DbErr) -> AuthError {
    AuthError::unavailable_detailed(UnavailableCause::StoreQuery, db_error_cause(&error))
}

/// PG、MySQL 的驱动文本会带出约束冲突的键值与连接地址，日志只写 core `ErrorCause` 的类别与错误码，与 Task、SeaORM plugin 同一词表；
/// SQLite 的说明只点名表、列与约束，不回显绑定值，所以接在后面：`code=1` 一个码覆盖缺表、缺列等各种语句错误，不带说明无从排查。
pub(crate) fn db_error_cause(error: &sea_orm::DbErr) -> String {
    let cause = kxed_plugin_seaorm::ErrorCause::of(error);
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

/// sqlx 在 BEGIN 回复前被取消时不计事务深度，连接带着服务器端事务回池：MySQL 之后的读停在旧快照，写不提交。
/// 独立任务让 BEGIN 总能完成，调用方已离开时事务随任务结束排队回滚。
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

impl AuthStore for SqlAuthStore {
    async fn health(&self) -> Result<(), AuthError> {
        self.check_health().await
    }

    async fn issue(
        &self,
        session: StoredAuthSession,
        policy: LoginPolicy,
        limit: usize,
        audit: &AuthAudit,
    ) -> Result<(), AuthError> {
        self.insert(session, policy, limit, audit).await
    }
    async fn replace(
        &self,
        current: &str,
        session: StoredAuthSession,
        audit: &AuthAudit,
    ) -> Result<bool, AuthError> {
        self.swap(current, session, audit).await
    }
    async fn rebind(&self, id: &str, from: &str, to: &str, now: i64) -> Result<bool, AuthError> {
        self.move_cookie(id, from, to, now).await
    }
    async fn load(
        &self,
        id: &str,
        now: i64,
        touch: bool,
    ) -> Result<Option<StoredAuthSession>, AuthError> {
        self.read(id, now, touch).await
    }
    async fn list(&self, subject: &str, now: i64) -> Result<Vec<StoredAuthSession>, AuthError> {
        self.list_records(subject, now).await
    }
    async fn revoke(
        &self,
        subject: &str,
        scope: RevokeScope,
        audit: &AuthAudit,
    ) -> Result<u64, AuthError> {
        self.remove(subject, scope, audit).await
    }
    async fn prune(&self, now: i64, limit: usize) -> Result<u64, AuthError> {
        self.prune_records(now, limit).await
    }
    fn is_process_local(&self) -> bool {
        self.process_local
    }
}
