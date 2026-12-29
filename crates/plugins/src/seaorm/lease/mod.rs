//! 基于数据库统一时钟的分布式 `WorkerLease` 原语：避免多节点本机时钟漂移双主，
//! 释放仅将 `expires_at_ms` 置 `0` 而不删行，确保 `fencing_token` 跨轮次单调递增防 ABA。

mod renewer;
mod sql;
#[cfg(test)]
mod tests;

use std::time::Duration;

use sea_orm::{
    ConnectionTrait, DatabaseConnection, DatabaseTransaction, DbErr, QueryResult, TransactionTrait,
};

pub use renewer::LeaseRenewer;

use crate::seaorm::{AsConnection, with_tx_retry};

/// 默认分布式租约表名。
pub const DEFAULT_WORKER_LEASE_TABLE: &str = "kxed_worker_leases";

const MAX_TABLE_NAME_LEN: usize = 64;
const MAX_LEASE_KEY_LEN: usize = 191;
const MAX_OWNER_ID_LEN: usize = 128;

/// 分布式后台任务租约凭据。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WorkerLease {
    pub lease_key: String,
    pub owner_id: String,
    pub fencing_token: i64,
    pub claimed_at_ms: i64,
    pub expires_at_ms: i64,
}

impl WorkerLease {
    /// 在默认表 [`DEFAULT_WORKER_LEASE_TABLE`] 上按需幂等建表。
    pub async fn ensure_table(db: &impl AsConnection) -> Result<(), DbErr> {
        WorkerLeaseStore::default().ensure_table(db).await
    }

    /// 在默认表 [`DEFAULT_WORKER_LEASE_TABLE`] 上原子抢占租约；仍被其他存活持有者占用时返回 `Ok(None)`。
    pub async fn acquire(
        db: &DatabaseConnection,
        lease_key: &str,
        owner_id: &str,
        ttl: Duration,
    ) -> Result<Option<Self>, DbErr> {
        WorkerLeaseStore::default()
            .acquire(db, lease_key, owner_id, ttl)
            .await
    }

    /// 在默认表 [`DEFAULT_WORKER_LEASE_TABLE`] 上按 `(lease_key, owner_id, fencing_token)` 条件续租。
    pub async fn renew(
        &self,
        db: &impl AsConnection,
        ttl: Duration,
    ) -> Result<Option<Self>, DbErr> {
        WorkerLeaseStore::default().renew(db, self, ttl).await
    }

    /// 在默认表 [`DEFAULT_WORKER_LEASE_TABLE`] 上核验当前租约是否仍归属本持有者且未按 DB 时钟过期。
    pub async fn verify_owned(&self, db: &impl AsConnection) -> Result<bool, DbErr> {
        WorkerLeaseStore::default().verify_owned(db, self).await
    }

    /// 在默认表 [`DEFAULT_WORKER_LEASE_TABLE`] 上于已有写事务内对租约行加 `FOR UPDATE` 行锁并核验归属与未过期。
    /// PostgreSQL 与 MySQL/TiDB 执行 `SELECT ... FOR UPDATE`，SQLite 依赖写事务级串行化。
    pub async fn verify_owned_for_update(&self, txn: &DatabaseTransaction) -> Result<bool, DbErr> {
        WorkerLeaseStore::default()
            .verify_owned_for_update(txn, self)
            .await
    }

    /// 在默认表 [`DEFAULT_WORKER_LEASE_TABLE`] 上启动后台自动续租守卫。
    #[must_use]
    pub fn spawn_renewer(&self, db: DatabaseConnection, ttl: Duration) -> LeaseRenewer {
        LeaseRenewer::spawn(db, self.clone(), ttl)
    }

    /// 在默认表 [`DEFAULT_WORKER_LEASE_TABLE`] 上条件释放租约（置 `expires_at_ms = 0`，保留 `fencing_token`）。
    pub async fn release(&self, db: &impl AsConnection) -> Result<bool, DbErr> {
        WorkerLeaseStore::default().release(db, self).await
    }
}

/// 绑定到指定数据表的分布式租约存储。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WorkerLeaseStore {
    table: String,
}

impl Default for WorkerLeaseStore {
    fn default() -> Self {
        Self {
            table: DEFAULT_WORKER_LEASE_TABLE.to_owned(),
        }
    }
}

impl WorkerLeaseStore {
    /// 创建绑定到自定义表名的租约存储；表名须符合 ASCII SQL 标识符规范（`[A-Za-z_][A-Za-z0-9_]*`，最长 64 字符）。
    pub fn new(table: impl Into<String>) -> Result<Self, DbErr> {
        let table = table.into();
        validate_table_name(&table)?;
        Ok(Self { table })
    }

    /// 返回当前绑定的租约表名。
    #[must_use]
    pub fn table(&self) -> &str {
        &self.table
    }

    /// 按需幂等创建租约表（兼容 SQLite、PostgreSQL、MySQL 与 TiDB）。
    pub async fn ensure_table(&self, db: &impl AsConnection) -> Result<(), DbErr> {
        let conn = db.as_connection();
        let stmt = sql::create_table_stmt(conn.get_database_backend(), &self.table)?;
        conn.execute_raw(stmt).await?;
        Ok(())
    }

    /// 读取数据库服务端当前 Unix 毫秒时间戳。
    pub async fn db_now_ms(&self, db: &impl AsConnection) -> Result<i64, DbErr> {
        let conn = db.as_connection();
        let stmt = sql::select_now_ms_stmt(conn.get_database_backend())?;
        let row = conn
            .query_one_raw(stmt)
            .await?
            .ok_or_else(|| DbErr::RecordNotFound("db_now_ms returned no row".to_owned()))?;
        row.try_get("", "now_ms")
    }

    /// 原子抢占 `lease_key`：优先接管已过期的既有行并使 `fencing_token + 1`，否则首次建行（`fencing_token = 1`）。
    /// 遇死锁、写冲突或 SQLite 锁竞争时自动经 [`with_tx_retry`] 退避重试；若仍被其他持有者有效占用则返回 `Ok(None)`。
    pub async fn acquire(
        &self,
        db: &DatabaseConnection,
        lease_key: &str,
        owner_id: &str,
        ttl: Duration,
    ) -> Result<Option<WorkerLease>, DbErr> {
        let lease_key = validate_text("lease_key", lease_key, MAX_LEASE_KEY_LEN)?;
        let owner_id = validate_text("owner_id", owner_id, MAX_OWNER_ID_LEN)?;
        let ttl_ms = duration_to_ttl_ms(ttl);
        let table = self.table.clone();

        with_tx_retry(db, move |txn| {
            let table = table.clone();
            let lease_key = lease_key.to_owned();
            let owner_id = owner_id.to_owned();
            async move {
                let backend = txn.get_database_backend();
                let takeover =
                    sql::takeover_expired_stmt(backend, &table, &lease_key, &owner_id, ttl_ms)?;
                let updated = txn.execute_raw(takeover).await?;
                if updated.rows_affected() == 1 {
                    let select = sql::select_lease_stmt(backend, &table, &lease_key, &owner_id)?;
                    let row = txn.query_one_raw(select).await?;
                    return row.map(lease_from_row).transpose();
                }

                let insert =
                    sql::insert_fresh_stmt(backend, &table, &lease_key, &owner_id, ttl_ms)?;
                let inserted = txn.execute_raw(insert).await?;
                if inserted.rows_affected() == 1 {
                    let select = sql::select_lease_stmt(backend, &table, &lease_key, &owner_id)?;
                    let row = txn.query_one_raw(select).await?;
                    return row.map(lease_from_row).transpose();
                }

                Ok(None)
            }
        })
        .await
    }

    /// 仅当 `(lease_key, owner_id, fencing_token)` 完全匹配且在 DB 时钟下尚未过期时续租，返回更新后的 [`WorkerLease`]。
    /// 租约已过期、已释放或被更大 `fencing_token` 接管时返回 `Ok(None)`。
    pub async fn renew(
        &self,
        db: &impl AsConnection,
        lease: &WorkerLease,
        ttl: Duration,
    ) -> Result<Option<WorkerLease>, DbErr> {
        let ttl_ms = duration_to_ttl_ms(ttl);
        let txn = db.as_connection().begin().await?;
        let backend = txn.get_database_backend();
        let stmt = sql::renew_stmt(
            backend,
            &self.table,
            &lease.lease_key,
            &lease.owner_id,
            lease.fencing_token,
            ttl_ms,
        )?;
        let updated = txn.execute_raw(stmt).await?;
        if updated.rows_affected() != 1 {
            txn.commit().await?;
            return Ok(None);
        }
        let select =
            sql::select_lease_stmt(backend, &self.table, &lease.lease_key, &lease.owner_id)?;
        let row = txn.query_one_raw(select).await?;
        txn.commit().await?;
        let next = row.map(lease_from_row).transpose()?;
        Ok(next.filter(|row| row.fencing_token == lease.fencing_token))
    }

    /// 校验 `(lease_key, owner_id, fencing_token)` 是否仍持有未过期租约；可直接传入业务写事务进行提交前防脑裂二次校验。
    pub async fn verify_owned(
        &self,
        db: &impl AsConnection,
        lease: &WorkerLease,
    ) -> Result<bool, DbErr> {
        let conn = db.as_connection();
        let stmt = sql::verify_owned_stmt(
            conn.get_database_backend(),
            &self.table,
            &lease.lease_key,
            &lease.owner_id,
            lease.fencing_token,
        )?;
        Ok(conn.query_one_raw(stmt).await?.is_some())
    }

    /// 在已有写事务内对租约行加 `FOR UPDATE` 行锁（PostgreSQL / MySQL / TiDB）并核验 `(lease_key, owner_id, fencing_token)` 归属与 DB 时钟未过期，
    /// 防止提交前被其他实例抢占导致脑裂覆写。
    pub async fn verify_owned_for_update(
        &self,
        txn: &DatabaseTransaction,
        lease: &WorkerLease,
    ) -> Result<bool, DbErr> {
        let stmt = sql::verify_owned_for_update_stmt(
            txn.get_database_backend(),
            &self.table,
            &lease.lease_key,
            &lease.owner_id,
            lease.fencing_token,
        )?;
        Ok(txn.query_one_raw(stmt).await?.is_some())
    }

    /// 在当前租约存储上启动后台自动续租守卫。
    #[must_use]
    pub fn spawn_renewer(
        &self,
        db: DatabaseConnection,
        lease: WorkerLease,
        ttl: Duration,
    ) -> LeaseRenewer {
        LeaseRenewer::spawn_with_store(self.clone(), db, lease, ttl)
    }

    /// 仅当 `(lease_key, owner_id, fencing_token)` 匹配且尚未释放时置 `expires_at_ms = 0`；保留行与 `fencing_token` 以防 ABA。
    pub async fn release(
        &self,
        db: &impl AsConnection,
        lease: &WorkerLease,
    ) -> Result<bool, DbErr> {
        let conn = db.as_connection();
        let stmt = sql::release_stmt(
            conn.get_database_backend(),
            &self.table,
            &lease.lease_key,
            &lease.owner_id,
            lease.fencing_token,
        )?;
        let updated = conn.execute_raw(stmt).await?;
        Ok(updated.rows_affected() == 1)
    }
}

fn lease_from_row(row: QueryResult) -> Result<WorkerLease, DbErr> {
    Ok(WorkerLease {
        lease_key: row.try_get("", "lease_key")?,
        owner_id: row.try_get("", "owner_id")?,
        fencing_token: row.try_get("", "fencing_token")?,
        claimed_at_ms: row.try_get("", "claimed_at_ms")?,
        expires_at_ms: row.try_get("", "expires_at_ms")?,
    })
}

fn duration_to_ttl_ms(ttl: Duration) -> i64 {
    i64::try_from(ttl.as_millis()).unwrap_or(i64::MAX).max(1)
}

fn validate_table_name(table: &str) -> Result<(), DbErr> {
    let mut chars = table.chars();
    let valid_first = chars
        .next()
        .is_some_and(|c| c.is_ascii_alphabetic() || c == '_');
    let valid_rest = chars.all(|c| c.is_ascii_alphanumeric() || c == '_');
    if !valid_first || !valid_rest || table.len() > MAX_TABLE_NAME_LEN {
        return Err(DbErr::Custom(format!(
            "invalid worker lease table name: {table}"
        )));
    }
    Ok(())
}

fn validate_text<'a>(field: &str, value: &'a str, max_len: usize) -> Result<&'a str, DbErr> {
    let trimmed = value.trim();
    if trimmed.is_empty() || trimmed.len() > max_len {
        return Err(DbErr::Custom(format!(
            "worker lease {field} must be 1..={max_len} bytes"
        )));
    }
    Ok(trimmed)
}
