use super::{
    active, begin_detached, inactive_at, live, unavailable, AuthError, LoginPolicy, RevokeScope,
    SqlAuthStore, StoredAuthSession,
};
use crate::auth::{AuthAudit, UnavailableCause};
use kxed_core::audit::SqlDialect;
use kxed_core::command::MAX_RUN_ROWS;
use sea_orm::sea_query::{
    Cond, Expr, ExprTrait, InsertStatement, LockType, OnConflict, Order, Query,
};
use sea_orm::{
    ConnectionTrait, DatabaseTransaction, IsolationLevel, SqliteTransactionMode, TransactionOptions,
};
use std::collections::BTreeSet;

impl SqlAuthStore {
    async fn begin(&self) -> Result<DatabaseTransaction, AuthError> {
        // MySQL 默认 REPEATABLE READ 在无匹配的删除上留间隙锁，不同账户并发登录会互相死锁；同账户写入已由账户行串行化。
        // TiDB 悲观事务在 REPEATABLE READ 下普通 SELECT 读事务开始时的快照，锁住账户行后的计数必须用 READ COMMITTED 读到已提交写入。
        // SQLite 先读后写的延迟事务在快照过期时直接 BUSY，写事务开始即取写锁。
        let options = match self.dialect {
            SqlDialect::MySql | SqlDialect::TiDb => TransactionOptions {
                isolation_level: Some(IsolationLevel::ReadCommitted),
                ..TransactionOptions::default()
            },
            SqlDialect::Sqlite => TransactionOptions {
                sqlite_transaction_mode: Some(SqliteTransactionMode::Immediate),
                ..TransactionOptions::default()
            },
            SqlDialect::Postgres => TransactionOptions::default(),
        };
        begin_detached(&self.database, options).await
    }

    async fn lock_account(
        &self,
        subject: &str,
        audit: &AuthAudit,
    ) -> Result<DatabaseTransaction, AuthError> {
        let transaction = self.begin().await?;
        // 固定账户行使首次登录、替换登录和全端撤销也能在多个进程间串行化。
        let (columns, values): (Vec<_>, Vec<_>) = self.created(&audit.by).into_iter().unzip();
        let query = Query::insert()
            .into_table(self.tables.subjects_iden())
            .columns(["namespace", "account"].into_iter().chain(columns))
            .values_panic(
                [
                    self.namespace.clone().into(),
                    crate::auth::stateful::token::digest(subject).into(),
                ]
                .into_iter()
                .chain(values),
            )
            .on_conflict(
                OnConflict::columns(["namespace", "account"])
                    .update_column("account")
                    .to_owned(),
            )
            .to_owned();
        transaction.execute(&query).await.map_err(unavailable)?;
        Ok(transaction)
    }

    pub(super) async fn insert(
        &self,
        session: StoredAuthSession,
        policy: LoginPolicy,
        limit: usize,
        audit: &AuthAudit,
    ) -> Result<(), AuthError> {
        if !(1..=1_024).contains(&limit) {
            return Err(AuthError::Invalid);
        }
        let now = audit.now;
        let subject = session.principal.subject.clone();
        // MySQL 排序规则可能忽略尾部空格，摘要保持设备标签的逐字节匹配。
        let device = crate::auth::stateful::token::digest(&session.info.device);
        let row = self.row(session, audit)?;
        let transaction = self.lock_account(&subject, audit).await?;
        let query = Query::delete()
            .from_table(self.tables.records_iden())
            .cond_where(self.account(&subject))
            .and_where(Expr::col("deleted_at").is_null())
            .cond_where(live(now).not())
            .to_owned();
        transaction.execute(&query).await.map_err(unavailable)?;
        let replaced = match policy {
            LoginPolicy::Concurrent => None,
            LoginPolicy::ReplaceDevice => Some(Cond::all().add(Expr::col("device").eq(device))),
            LoginPolicy::ReplaceAll => Some(Cond::all()),
        };
        if let Some(replaced) = replaced {
            let condition = self.account(&subject).add(replaced);
            self.retire(&transaction, condition, audit).await?;
        }
        let query = Query::select()
            .from(self.tables.records_iden())
            .expr_as(Expr::col("id").count(), "count")
            .cond_where(self.account(&subject))
            .cond_where(active(now))
            .to_owned();
        let count: i64 = transaction
            .query_one(&query)
            .await
            .map_err(unavailable)?
            .ok_or_else(|| {
                AuthError::unavailable_detailed(
                    UnavailableCause::StoreQuery,
                    "count returned no row",
                )
            })?
            .try_get("", "count")
            .map_err(unavailable)?;
        if count >= limit as i64 {
            return Err(AuthError::Capacity);
        }
        transaction.execute(&row).await.map_err(unavailable)?;
        transaction.commit().await.map_err(unavailable)
    }

    pub(super) async fn swap(
        &self,
        current: &str,
        session: StoredAuthSession,
        audit: &AuthAudit,
    ) -> Result<bool, AuthError> {
        let subject = session.principal.subject.clone();
        let row = self.row(session, audit)?;
        let transaction = self.lock_account(&subject, audit).await?;
        let condition = self
            .account(&subject)
            .add(Expr::col("id").eq(current))
            .add(active(audit.now));
        if self.retire(&transaction, condition, audit).await? != 1 {
            return Ok(false);
        }
        transaction.execute(&row).await.map_err(unavailable)?;
        transaction.commit().await.map_err(unavailable)?;
        Ok(true)
    }

    pub(super) async fn move_cookie(
        &self,
        id: &str,
        from: &str,
        to: &str,
        now: i64,
    ) -> Result<bool, AuthError> {
        let query = Query::update()
            .table(self.tables.records_iden())
            .value("cookie_id", to)
            .cond_where(self.scope())
            .and_where(Expr::col("id").eq(id))
            .and_where(Expr::col("cookie_id").eq(from))
            .cond_where(active(now))
            .to_owned();
        let result = self.database.execute(&query).await.map_err(unavailable)?;
        Ok(result.rows_affected() == 1)
    }

    fn row(
        &self,
        session: StoredAuthSession,
        audit: &AuthAudit,
    ) -> Result<InsertStatement, AuthError> {
        if !session.is_active(audit.now) {
            return Err(AuthError::Invalid);
        }
        let body = serde_json::to_string(&session).map_err(|_| AuthError::Invalid)?;
        if body.len() > 32_768 {
            return Err(AuthError::Invalid);
        }
        let inactive_at = inactive_at(&session.info, session.info.last_seen_at);
        let (columns, values): (Vec<_>, Vec<_>) = self.created(&audit.by).into_iter().unzip();
        Ok(Query::insert()
            .into_table(self.tables.records_iden())
            .columns(
                [
                    "namespace",
                    "id",
                    "account",
                    "device",
                    "expires_at",
                    "idle_secs",
                    "last_seen_at",
                    "cookie_id",
                    "body",
                ]
                .into_iter()
                .chain(columns),
            )
            .values_panic(
                [
                    self.namespace.clone().into(),
                    session.info.id.into(),
                    crate::auth::stateful::token::digest(&session.principal.subject).into(),
                    crate::auth::stateful::token::digest(&session.info.device).into(),
                    inactive_at.into(),
                    (session.info.idle_secs as i64).into(),
                    session.info.last_seen_at.into(),
                    session.cookie_id.into(),
                    body.into(),
                ]
                .into_iter()
                .chain(values),
            )
            .to_owned())
    }

    pub(super) async fn remove(
        &self,
        subject: &str,
        scope: RevokeScope,
        audit: &AuthAudit,
    ) -> Result<u64, AuthError> {
        let transaction = self.lock_account(subject, audit).await?;
        let mut condition = self.account(subject);
        match scope {
            RevokeScope::All => (),
            RevokeScope::Session(id) => {
                condition = condition.add(Expr::col("id").eq(id));
            }
            RevokeScope::Except(id) => {
                condition = condition.add(Expr::col("id").ne(id));
            }
            RevokeScope::Device(device) => {
                condition = condition
                    .add(Expr::col("device").eq(crate::auth::stateful::token::digest(&device)));
            }
        }
        let revoked = self.retire(&transaction, condition, audit).await?;
        transaction.commit().await.map_err(unavailable)?;
        Ok(revoked)
    }

    pub(super) async fn prune_records(&self, now: i64, limit: usize) -> Result<u64, AuthError> {
        let query = Query::select()
            .from(self.tables.records_iden())
            .columns(["id", "account"])
            .cond_where(self.scope())
            .and_where(Expr::col("expires_at").lte(now))
            .order_by("expires_at", Order::Asc)
            .limit(limit.min(MAX_RUN_ROWS) as u64)
            .to_owned();
        let rows = self.database.query_all(&query).await.map_err(unavailable)?;
        let mut ids = Vec::with_capacity(rows.len());
        let mut accounts = BTreeSet::new();
        for row in rows {
            ids.push(row.try_get::<String>("", "id").map_err(unavailable)?);
            accounts.insert(row.try_get::<String>("", "account").map_err(unavailable)?);
        }
        if ids.is_empty() {
            return Ok(0);
        }
        let transaction = self.begin().await?;
        // 登录与撤销先锁账户行再经账户索引改会话；清理按账户排序先锁同一批账户行，按主键删除才不会与之形成相反的加锁顺序。
        let query = Query::select()
            .from(self.tables.subjects_iden())
            .column("account")
            .cond_where(self.scope())
            .and_where(Expr::col("account").is_in(accounts))
            .order_by("account", Order::Asc)
            .lock(LockType::Update)
            .to_owned();
        transaction.query_all(&query).await.map_err(unavailable)?;
        let query = Query::delete()
            .from_table(self.tables.records_iden())
            .cond_where(self.scope())
            .cond_where(active(now).not())
            .and_where(Expr::col("expires_at").lte(now))
            .and_where(Expr::col("id").is_in(ids))
            .to_owned();
        let deleted = transaction
            .execute(&query)
            .await
            .map_err(unavailable)?
            .rows_affected();
        transaction.commit().await.map_err(unavailable)?;
        Ok(deleted)
    }
}
