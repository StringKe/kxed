use super::AuthStore;
use crate::auth::{AuthAudit, AuthError, LoginPolicy, RevokeScope, StoredAuthSession};
use kxed_core::audit::{ActorIdKind, SqlDialect};
use sea_orm::sea_query::{Cond, Expr, ExprTrait, Query, SelectStatement};
use sea_orm::{ConnectionTrait, DatabaseConnection, DatabaseConnectionType};

mod audit;
mod comments;
mod evolve;
mod health;
mod locality;
mod query;
mod schema;
mod tables;
#[cfg(all(test, feature = "auth-sqlite"))]
mod tests;
mod write;

use query::{
    active, decode_with_absolute_expiry, dialect, inactive_at, inactive_at_capped, live, ts_val,
    unavailable,
};
pub(crate) use query::{begin_detached, db_error_cause};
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

    /// 账户行已锁定。MySQL 按已有会话主键写，避免对不同新账户持有同一段间隙锁。
    async fn login_targets(
        &self,
        transaction: &sea_orm::DatabaseTransaction,
        subject: &str,
    ) -> Result<Option<Cond>, AuthError> {
        let account = self.account(subject);
        if self.dialect != SqlDialect::MySql {
            return Ok(Some(account));
        }
        let query = Query::select()
            .from(self.tables.records_iden())
            .column("id")
            .cond_where(account)
            .and_where(Expr::col("deleted_at").is_null())
            .limit(1_025)
            .to_owned();
        let rows = transaction.query_all(&query).await.map_err(unavailable)?;
        if rows.is_empty() {
            return Ok(None);
        }
        if rows.len() > 1_024 {
            return Ok(Some(self.account(subject)));
        }
        let ids = rows
            .into_iter()
            .map(|row| row.try_get::<String>("", "id").map_err(unavailable))
            .collect::<Result<Vec<_>, _>>()?;
        Ok(Some(self.scope().add(Expr::col("id").is_in(ids))))
    }

    fn select(&self) -> SelectStatement {
        Query::select()
            .from(self.tables.records_iden())
            .columns([
                "id",
                "body",
                "last_seen_at",
                "cookie_id",
                "absolute_expires_at",
            ])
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
        let (mut record, row_abs_exp) = decode_with_absolute_expiry(row)?;
        let abs_exp = row_abs_exp.map_or(record.info.expires_at, |abs| {
            Ord::min(record.info.expires_at, abs)
        });
        // 已达到绝对过期上限时不再放行也不再滑动续期。
        if now >= abs_exp {
            return Ok(None);
        }
        // 活动时间按节流间隔写回，避免高频请求每秒写库；更新条件仅命中现存活跃行，并发撤销后不会被复活。
        if touch && super::should_touch(&record.info, now) {
            let next_exp = inactive_at_capped(&record.info, now, abs_exp);
            let query = Query::update()
                .table(self.tables.records_iden())
                .value("last_seen_at", now)
                .value("last_seen_at_utc", ts_val(now))
                .value("expires_at", next_exp)
                .value("expires_at_utc", ts_val(next_exp))
                .value("absolute_expires_at", ts_val(abs_exp))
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
        let mut sessions = Vec::with_capacity(rows.len());
        for row in rows {
            let (record, row_abs_exp) = decode_with_absolute_expiry(row)?;
            let abs_exp = row_abs_exp.map_or(record.info.expires_at, |abs| {
                Ord::min(record.info.expires_at, abs)
            });
            if now < abs_exp {
                sessions.push(record);
            }
        }
        Ok(sessions)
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
