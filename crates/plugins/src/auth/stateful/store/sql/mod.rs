use super::AuthStore;
use crate::auth::{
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
mod tables;
mod write;

pub use tables::{AuthTables, AuthTablesError};

/// 续期写入的预算上限；实际预算再扣到外层期限前 `RENEW_MARGIN`，读取偏慢时已确认的认证也不被拖成超时。
const RENEW_BUDGET: std::time::Duration = std::time::Duration::from_millis(500);
const RENEW_MARGIN: std::time::Duration = std::time::Duration::from_millis(100);
const RENEW_CONCURRENCY: usize = 4;

/// 基于 SQLite、PostgreSQL、MySQL 或 TiDB 的持久化认证记录存储，按 `namespace` 隔离多守卫数据并内置独立健康探测连接与有界续期控制。
#[derive(Clone)]
pub struct SqlAuthStore {
    database: DatabaseConnection,
    probe: Option<DatabaseConnection>,
    namespace: String,
    tables: AuthTables,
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
        Self::new_with_tables(database, namespace, AuthTables::default()).await
    }

    /// 使用自定义 [`AuthTables`] 构造有状态认证 SQL 存储。
    pub async fn new_with_tables(
        database: DatabaseConnection,
        namespace: impl Into<String>,
        tables: AuthTables,
    ) -> Result<Self, AuthError> {
        tables.validate().map_err(|_| AuthError::Invalid)?;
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
            tables,
            dialect,
            process_local,
            renewals: std::sync::Arc::new(tokio::sync::Semaphore::new(RENEW_CONCURRENCY)),
        })
    }

    /// 覆写当前存储使用的表名配置；表名不合法或重复时返回 [`AuthError::Invalid`]。
    pub fn with_tables(mut self, tables: AuthTables) -> Result<Self, AuthError> {
        tables.validate().map_err(|_| AuthError::Invalid)?;
        self.tables = tables;
        Ok(self)
    }

    /// 返回当前存储绑定的表名配置。
    pub fn tables(&self) -> &AuthTables {
        &self.tables
    }

    /// 审计 id 列按 `kind` 建表，必须与应用 `audit.actor_id_type` 一致。
    pub async fn migrate(
        database: &DatabaseConnection,
        kind: ActorIdKind,
    ) -> Result<(), AuthError> {
        Self::migrate_with_tables(database, kind, &AuthTables::default()).await
    }

    /// 使用自定义 [`AuthTables`] 建表，审计 id 列按 `kind` 生成。
    pub async fn migrate_with_tables(
        database: &DatabaseConnection,
        kind: ActorIdKind,
        tables: &AuthTables,
    ) -> Result<(), AuthError> {
        schema::migrate(database, kind, tables)
            .await
            .map_err(schema::MigrateError::into_auth)
    }

    /// 同 `migrate_with_tables`，结构不符时错误文本点名表与列，供启动失败信息使用。
    pub(crate) async fn migrate_explained_with_tables(
        database: &DatabaseConnection,
        kind: ActorIdKind,
        tables: &AuthTables,
    ) -> Result<(), schema::MigrateError> {
        schema::migrate(database, kind, tables).await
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
            .add(Expr::col("account").eq(crate::auth::stateful::token::digest(subject)))
    }

    fn select(&self) -> SelectStatement {
        Query::select()
            .from(self.tables.records_iden())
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
        // 活动时间按整秒记录，同一秒内重复认证不写库；更新条件仅命中现存活跃行，并发撤销后不会被复活。
        if touch && record.info.last_seen_at < now {
            let query = Query::update()
                .table(self.tables.records_iden())
                .value("last_seen_at", now)
                .value("expires_at", inactive_at(&record.info, now))
                .cond_where(condition)
                .and_where(Expr::col("last_seen_at").lt(now))
                .to_owned();
            // 超时丢弃的语句仍会占用池内连接直至归还检查结束；将续期放入受信号量约束的独立任务，最多占用 RENEW_CONCURRENCY 条连接以保障认证读取可用。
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

/// 未软删除且未过期；软删除记录保留至保留期结束等待清理，不参与认证与列举。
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

#[cfg(all(test, feature = "auth-sqlite"))]
mod custom_prefix_tests {
    use super::{AuthTables, SqlAuthStore};
    use crate::auth::{
        AuthAudit, AuthKind, AuthPrincipal, AuthSessionInfo, AuthStore, LoginPolicy, RevokeScope,
        StoredAuthSession,
    };
    use kxed_core::audit::{Actor, ActorIdKind};
    use sea_orm::{ConnectOptions, ConnectionTrait, Database, DbBackend, Statement};

    fn sample_session(id: &str, subject: &str, now: i64) -> StoredAuthSession {
        StoredAuthSession {
            info: AuthSessionInfo {
                id: id.to_owned(),
                guard: kxed_core::GuardName::new("web").unwrap(),
                subject: subject.to_owned(),
                tenant: None,
                kind: AuthKind::Session,
                device: "browser".to_owned(),
                abilities: Vec::new(),
                created_at: now,
                last_seen_at: now,
                expires_at: now + 3_600,
                idle_secs: 600,
                remember: false,
                impersonator: None,
                ip: None,
                user_agent: None,
            },
            principal: AuthPrincipal::new(subject),
            token_hash: None,
            cookie_id: Some("cookie-a".to_owned()),
        }
    }

    #[tokio::test]
    async fn custom_prefix_tables_support_full_lifecycle_without_default_tables() {
        let mut options = ConnectOptions::new("sqlite::memory:");
        options.max_connections(1).sqlx_logging(false);
        let db = Database::connect(options).await.unwrap();

        let tables = AuthTables::with_prefix("tenant_a").unwrap();
        let kind = ActorIdKind::Varchar(64);
        SqlAuthStore::migrate_with_tables(&db, kind, &tables)
            .await
            .unwrap();
        // 幂等二次迁移必须成功
        SqlAuthStore::migrate_with_tables(&db, kind, &tables)
            .await
            .unwrap();

        let store = SqlAuthStore::new_with_tables(db.clone(), "web", tables.clone())
            .await
            .unwrap();
        store.health().await.unwrap();

        let audit = AuthAudit {
            now: 1_000,
            by: Actor::system().stamp(kind).unwrap(),
            retention_secs: 0,
        };
        store
            .issue(
                sample_session("sess-1", "alice", 1_000),
                LoginPolicy::Concurrent,
                4,
                &audit,
            )
            .await
            .unwrap();

        let loaded = store.load("sess-1", 1_005, true).await.unwrap().unwrap();
        assert_eq!(loaded.info.last_seen_at, 1_005);

        assert!(store
            .rebind("sess-1", "cookie-a", "cookie-b", 1_006)
            .await
            .unwrap());
        let listed = store.list("alice", 1_007).await.unwrap();
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].cookie_id.as_deref(), Some("cookie-b"));

        let replaced = store
            .replace("sess-1", sample_session("sess-2", "alice", 1_010), &audit)
            .await
            .unwrap();
        assert!(replaced);

        let revoked = store
            .revoke("alice", RevokeScope::All, &audit)
            .await
            .unwrap();
        assert_eq!(revoked, 1);
        assert!(store.load("sess-2", 1_011, false).await.unwrap().is_none());

        // 确认仅创建了自定义前缀表，默认 kxed_auth_* 表不存在。
        let rows = db
            .query_all_raw(Statement::from_string(
                DbBackend::Sqlite,
                "SELECT name FROM sqlite_master WHERE type = 'table' ORDER BY name",
            ))
            .await
            .unwrap();
        let names: Vec<String> = rows
            .into_iter()
            .map(|r| r.try_get("", "name").unwrap())
            .collect();
        assert!(names.contains(&tables.subjects), "{names:?}");
        assert!(names.contains(&tables.records), "{names:?}");
        assert!(!names.iter().any(|n| n.starts_with("kxed_auth_")), "{names:?}");
    }
}
