use super::AuthStore;
use crate::{AuthError, AuthFuture, LoginPolicy, RevokeScope, StoredAuthSession};
use sea_orm::sea_query::{Cond, Expr, ExprTrait, Query, SelectStatement};
use sea_orm::{
    ConnectionTrait, DatabaseConnection, DatabaseConnectionType, DbBackend, QueryResult,
};

mod schema;
mod write;

const TABLE: &str = "kxed_auth_sessions";
const ACCOUNTS: &str = "kxed_auth_accounts";

#[derive(Clone)]
pub struct SqlAuthStore {
    database: DatabaseConnection,
    namespace: String,
}

impl SqlAuthStore {
    pub fn new(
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
        if !matches!(
            database.get_database_backend(),
            DbBackend::Postgres | DbBackend::MySql | DbBackend::Sqlite
        ) {
            return Err(AuthError::Invalid);
        }
        Ok(Self {
            database,
            namespace,
        })
    }

    pub async fn migrate(database: &DatabaseConnection) -> Result<(), AuthError> {
        schema::migrate(database).await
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
            .columns(["id", "body", "last_seen_at"])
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
        if touch {
            let query = Query::update()
                .table(TABLE)
                .value(
                    "last_seen_at",
                    Expr::case(Expr::col("last_seen_at").lt(now), now)
                        .finally(Expr::col("last_seen_at")),
                )
                .cond_where(condition.clone())
                .to_owned();
            // 部分 MySQL 连接返回 changed rows，不能把同秒活动的零更新解释为记录不存在。
            self.database.execute(&query).await.map_err(unavailable)?;
        }
        let query = self.select().cond_where(condition).to_owned();
        self.database
            .query_one(&query)
            .await
            .map_err(unavailable)?
            .map(decode)
            .transpose()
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

fn active(now: i64) -> Cond {
    Cond::all().add(Expr::col("expires_at").gt(now)).add(
        Cond::any().add(Expr::col("idle_seconds").eq(0_i64)).add(
            Expr::col("last_seen_at")
                .add(Expr::col("idle_seconds"))
                .gt(now),
        ),
    )
}

fn decode(row: QueryResult) -> Result<StoredAuthSession, AuthError> {
    let body: String = row.try_get("", "body").map_err(unavailable)?;
    if body.len() > 32_768 {
        return Err(AuthError::Unavailable);
    }
    let mut record: StoredAuthSession =
        serde_json::from_str(&body).map_err(|_| AuthError::Unavailable)?;
    let id: String = row.try_get("", "id").map_err(unavailable)?;
    if record.info.id != id
        || record.info.subject != record.principal.subject
        || record.info.tenant != record.principal.tenant
    {
        return Err(AuthError::Unavailable);
    }
    record.info.last_seen_at = row.try_get("", "last_seen_at").map_err(unavailable)?;
    Ok(record)
}

fn unavailable(_: sea_orm::DbErr) -> AuthError {
    AuthError::Unavailable
}

impl AuthStore for SqlAuthStore {
    fn health(&self) -> AuthFuture<'_, ()> {
        Box::pin(async move {
            let query = self.select().limit(1).to_owned();
            if let Some(row) = self.database.query_one(&query).await.map_err(unavailable)? {
                decode(row)?;
            }
            let query = Query::select()
                .from(ACCOUNTS)
                .column("account")
                .cond_where(self.scope())
                .limit(1)
                .to_owned();
            self.database.query_one(&query).await.map_err(unavailable)?;
            Ok(())
        })
    }

    fn issue(
        &self,
        session: StoredAuthSession,
        policy: LoginPolicy,
        limit: usize,
        now: i64,
    ) -> AuthFuture<'_, ()> {
        Box::pin(self.insert(session, policy, limit, now))
    }
    fn replace<'a>(
        &'a self,
        current: &'a str,
        session: StoredAuthSession,
        now: i64,
    ) -> AuthFuture<'a, bool> {
        Box::pin(self.swap(current, session, now))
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
    fn revoke<'a>(&'a self, subject: &'a str, scope: RevokeScope) -> AuthFuture<'a, u64> {
        Box::pin(self.remove(subject, scope))
    }
    fn prune(&self, now: i64, limit: usize) -> AuthFuture<'_, u64> {
        Box::pin(self.prune_records(now, limit))
    }
}
