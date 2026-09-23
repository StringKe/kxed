use super::{
    active, unavailable, AuthError, LoginPolicy, RevokeScope, SqlAuthStore, StoredAuthSession,
    ACCOUNTS, TABLE,
};
use sea_orm::sea_query::{Cond, Expr, ExprTrait, OnConflict, Order, Query};
use sea_orm::{ConnectionTrait, DatabaseTransaction, TransactionTrait};

impl SqlAuthStore {
    async fn lock_account(&self, subject: &str) -> Result<DatabaseTransaction, AuthError> {
        let transaction = self.database.begin().await.map_err(unavailable)?;
        // 固定账户行使首次登录、替换登录和全端撤销也能在多个进程间串行化。
        let query = Query::insert()
            .into_table(ACCOUNTS)
            .columns(["namespace", "account"])
            .values_panic([
                self.namespace.clone().into(),
                crate::stateful::token::digest(subject).into(),
            ])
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
        now: i64,
    ) -> Result<(), AuthError> {
        if !(1..=1_024).contains(&limit) || !session.active(now) {
            return Err(AuthError::Invalid);
        }
        let body = serde_json::to_string(&session).map_err(|_| AuthError::Invalid)?;
        if body.len() > 32_768 {
            return Err(AuthError::Invalid);
        }
        let transaction = self.lock_account(&session.principal.subject).await?;
        // MySQL 排序规则可能忽略尾部空格，摘要保持设备标签的逐字节匹配。
        let device = crate::stateful::token::digest(&session.info.device);
        let mut expired_or_replaced = Cond::any().add(active(now).not());
        match policy {
            LoginPolicy::Concurrent => (),
            LoginPolicy::ReplaceDevice => {
                expired_or_replaced =
                    expired_or_replaced.add(Expr::col("device").eq(device.clone()));
            }
            LoginPolicy::ReplaceAll => {
                expired_or_replaced = expired_or_replaced.add(Expr::val(1).eq(1));
            }
        }
        let query = Query::delete()
            .from_table(TABLE)
            .cond_where(self.account(&session.principal.subject))
            .cond_where(expired_or_replaced)
            .to_owned();
        transaction.execute(&query).await.map_err(unavailable)?;
        let query = Query::select()
            .from(TABLE)
            .expr_as(Expr::col("id").count(), "count")
            .cond_where(self.account(&session.principal.subject))
            .to_owned();
        let count: i64 = transaction
            .query_one(&query)
            .await
            .map_err(unavailable)?
            .ok_or(AuthError::Unavailable)?
            .try_get("", "count")
            .map_err(unavailable)?;
        if count >= limit as i64 {
            return Err(AuthError::Capacity);
        }
        let query = Query::insert()
            .into_table(TABLE)
            .columns([
                "namespace",
                "id",
                "account",
                "device",
                "expires_at",
                "idle_seconds",
                "last_seen_at",
                "body",
            ])
            .values_panic([
                self.namespace.clone().into(),
                session.info.id.into(),
                crate::stateful::token::digest(&session.principal.subject).into(),
                device.into(),
                session.info.expires_at.into(),
                (session.info.idle_seconds as i64).into(),
                session.info.last_seen_at.into(),
                body.into(),
            ])
            .to_owned();
        transaction.execute(&query).await.map_err(unavailable)?;
        transaction.commit().await.map_err(unavailable)
    }

    pub(super) async fn remove(&self, subject: &str, scope: RevokeScope) -> Result<u64, AuthError> {
        let transaction = self.lock_account(subject).await?;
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
                condition =
                    condition.add(Expr::col("device").eq(crate::stateful::token::digest(&device)));
            }
        }
        let query = Query::delete()
            .from_table(TABLE)
            .cond_where(condition)
            .to_owned();
        let deleted = transaction
            .execute(&query)
            .await
            .map_err(unavailable)?
            .rows_affected();
        transaction.commit().await.map_err(unavailable)?;
        Ok(deleted)
    }

    pub(super) async fn prune_records(&self, now: i64, limit: usize) -> Result<u64, AuthError> {
        let query = Query::select()
            .from(TABLE)
            .column("id")
            .cond_where(self.scope())
            .cond_where(active(now).not())
            .order_by("expires_at", Order::Asc)
            .limit(limit.min(10_000) as u64)
            .to_owned();
        let rows = self.database.query_all(&query).await.map_err(unavailable)?;
        let ids = rows
            .into_iter()
            .map(|row| row.try_get::<String>("", "id").map_err(unavailable))
            .collect::<Result<Vec<_>, _>>()?;
        if ids.is_empty() {
            return Ok(0);
        }
        let query = Query::delete()
            .from_table(TABLE)
            .cond_where(self.scope())
            .cond_where(active(now).not())
            .and_where(Expr::col("id").is_in(ids))
            .to_owned();
        Ok(self
            .database
            .execute(&query)
            .await
            .map_err(unavailable)?
            .rows_affected())
    }
}
