use super::query::{single_device_key, ts_val};
use super::{
    AuthError, LoginPolicy, RevokeScope, SqlAuthStore, StoredAuthSession, active, begin_detached,
    inactive_at, live, unavailable,
};
use crate::auth::stateful::store::evict_oldest_ids;
use crate::auth::{AuthAudit, UnavailableCause};
use kxed_core::audit::SqlDialect;
use sea_orm::sea_query::{Cond, Expr, ExprTrait, InsertStatement, LockType, OnConflict, Query};
use sea_orm::{ConnectionTrait, DatabaseTransaction, SqliteTransactionMode, TransactionOptions};

impl SqlAuthStore {
    pub(super) async fn begin(&self) -> Result<DatabaseTransaction, AuthError> {
        begin_detached(&self.database, write_transaction_options(self.dialect)).await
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
        let single_dev_key = matches!(policy, LoginPolicy::ReplaceAll)
            .then(|| single_device_key(&self.namespace, &subject));
        let row = self.row(session, single_dev_key, audit)?;
        let transaction = self.lock_account(&subject, audit).await?;
        let Some(targets) = self.login_targets(&transaction, &subject).await? else {
            transaction.execute(&row).await.map_err(unavailable)?;
            return transaction.commit().await.map_err(unavailable);
        };
        let query = Query::delete()
            .from_table(self.tables.records_iden())
            .cond_where(targets.clone())
            .and_where(Expr::col("deleted_at").is_null())
            .cond_where(live(now).not())
            .to_owned();
        transaction.execute(&query).await.map_err(unavailable)?;
        let replaced = match policy {
            LoginPolicy::Concurrent | LoginPolicy::EvictOldest { .. } => None,
            LoginPolicy::ReplaceDevice => Some(Cond::all().add(Expr::col("device").eq(device))),
            LoginPolicy::ReplaceAll => Some(Cond::all()),
        };
        if let Some(replaced) = replaced {
            let condition = targets.clone().add(replaced);
            self.retire(&transaction, condition, audit).await?;
        }
        if policy.is_evict_oldest() {
            let mut query = Query::select()
                .from(self.tables.records_iden())
                .columns(["id", "body"])
                .cond_where(targets)
                .cond_where(active(now))
                .to_owned();
            if matches!(self.dialect, SqlDialect::MySql | SqlDialect::TiDb) {
                query.lock(LockType::Update);
            }
            let rows = transaction.query_all(&query).await.map_err(unavailable)?;
            let mut active_entries = Vec::with_capacity(rows.len());
            for row in rows {
                let id: String = row.try_get("", "id").map_err(unavailable)?;
                let body: String = row.try_get("", "body").map_err(unavailable)?;
                let decoded = StoredAuthSession::decode_body(&body, &id)?;
                active_entries.push((decoded.info.effective_created_at_ms(), id));
            }
            let evict_ids = evict_oldest_ids(active_entries, limit);
            if !evict_ids.is_empty() {
                let condition = self.account(&subject).add(Expr::col("id").is_in(evict_ids));
                self.retire(&transaction, condition, audit).await?;
            }
        } else {
            let mut query = Query::select()
                .from(self.tables.records_iden())
                .expr_as(Expr::col("id").count(), "count")
                .cond_where(targets)
                .cond_where(active(now))
                .to_owned();
            if matches!(self.dialect, SqlDialect::MySql | SqlDialect::TiDb) {
                query.lock(LockType::Update);
            }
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
        let transaction = self.lock_account(&subject, audit).await?;
        let condition = self
            .account(&subject)
            .add(Expr::col("id").eq(current))
            .add(active(audit.now));
        let existing_key: Option<String> = {
            let query = Query::select()
                .from(self.tables.records_iden())
                .column("active_single_device_key")
                .cond_where(condition.clone())
                .to_owned();
            transaction
                .query_one(&query)
                .await
                .map_err(unavailable)?
                .and_then(|row| {
                    row.try_get::<Option<String>>("", "active_single_device_key")
                        .ok()
                        .flatten()
                })
        };
        if self.retire(&transaction, condition, audit).await? != 1 {
            return Ok(false);
        }
        let row = self.row(session, existing_key, audit)?;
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
        active_single_device_key: Option<String>,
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
        let abs_expires_at = session.info.expires_at;
        let last_seen_at = session.info.last_seen_at;
        let device_id = sanitize_ascii_device_id(&session.info.device);
        let amr_json = serde_json::to_string(&session.info.amr).map_err(|_| AuthError::Invalid)?;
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
                    "expires_at_utc",
                    "last_seen_at_utc",
                    "absolute_expires_at",
                    "device_id",
                    "amr_json",
                    "active_single_device_key",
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
                    last_seen_at.into(),
                    session.cookie_id.into(),
                    body.into(),
                    ts_val(inactive_at).into(),
                    ts_val(last_seen_at).into(),
                    ts_val(abs_expires_at).into(),
                    device_id.into(),
                    Some(amr_json).into(),
                    active_single_device_key.into(),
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
}

/// 仅当 `device` 为可见 ASCII 字符且不超过 128 字节时原样写入 `device_id`（兼容 `ascii_bin` 列）；
/// 含非 ASCII 字符或超长时写入其 SHA-256 十六进制摘要，避免 MySQL/TiDB `ascii` 字符集报错。
fn sanitize_ascii_device_id(device: &str) -> Option<String> {
    if device.is_empty() {
        return None;
    }
    if device.len() <= 128 && device.bytes().all(|b| b.is_ascii_graphic() || b == b' ') {
        Some(device.to_owned())
    } else {
        Some(crate::auth::stateful::token::digest(device))
    }
}

/// MySQL/TiDB 不发送 `SET TRANSACTION ISOLATION LEVEL`（TiDB Cloud Essential 报 1227 拒绝），
/// 锁住账户行后的活跃计数改为 `SELECT ... FOR UPDATE` 当前读；SQLite 写事务开始即取写锁。
fn write_transaction_options(dialect: SqlDialect) -> TransactionOptions {
    match dialect {
        SqlDialect::Sqlite => TransactionOptions {
            sqlite_transaction_mode: Some(SqliteTransactionMode::Immediate),
            ..TransactionOptions::default()
        },
        SqlDialect::MySql | SqlDialect::TiDb | SqlDialect::Postgres => {
            TransactionOptions::default()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::write_transaction_options;
    use kxed_core::audit::SqlDialect;

    #[test]
    fn mysql_and_tidb_auth_writes_never_set_transaction_isolation() {
        for dialect in [SqlDialect::MySql, SqlDialect::TiDb] {
            let options = write_transaction_options(dialect);
            assert_eq!(options.isolation_level, None, "{dialect:?}");
            assert_eq!(options.access_mode, None, "{dialect:?}");
        }
    }
}
