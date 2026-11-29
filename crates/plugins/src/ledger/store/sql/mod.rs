//! 基于 `kxed-plugins::seaorm` 的 SQL 账本存储后端，兼容 SQLite 与 PostgreSQL。

mod codec;
mod ops;
mod query;
mod schema;

use crate::seaorm::sea_orm::{DatabaseConnection, DatabaseConnectionType};

use crate::ledger::core::{Account, CommittedBatch};

use super::error::StoreError;
use super::types::{
    ColdTransferLookup, CommitReceipt, GroupSnapshot, GroupState, LedgerCommitEvent,
};
use super::{LedgerStore, StoreFuture};

/// 基于 SeaORM [`DatabaseConnection`] 的 SQL [`LedgerStore`] 实现。
#[derive(Clone)]
pub struct SqlLedgerStore {
    database: DatabaseConnection,
}

impl std::fmt::Debug for SqlLedgerStore {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SqlLedgerStore")
            .field("backend", &self.database.get_database_backend())
            .finish()
    }
}

impl SqlLedgerStore {
    /// 基于已连接的 [`DatabaseConnection`] 构造 SQL 存储后端。
    pub fn new(database: DatabaseConnection) -> Result<Self, StoreError> {
        if matches!(database.inner, DatabaseConnectionType::Disconnected) {
            return Err(StoreError::Unavailable(
                "ledger sql store requires a connected database".to_owned(),
            ));
        }
        Ok(Self { database })
    }

    /// 幂等初始化账本所需的 5 张核心表与索引。
    pub async fn ensure_schema(&self) -> Result<(), StoreError> {
        schema::ensure_schema(&self.database).await
    }
}

impl LedgerStore for SqlLedgerStore {
    fn claim_group<'a>(
        &'a self,
        group_id: &'a str,
        fence: u64,
    ) -> StoreFuture<'a, Result<GroupState, StoreError>> {
        Box::pin(async move { ops::claim_group(&self.database, group_id, fence).await })
    }

    fn commit_batch<'a>(
        &'a self,
        group_id: &'a str,
        fence: u64,
        batch: &'a CommittedBatch,
    ) -> StoreFuture<'a, Result<CommitReceipt, StoreError>> {
        Box::pin(async move { ops::commit_batch(&self.database, group_id, fence, batch).await })
    }

    fn load_account<'a>(
        &'a self,
        group_id: &'a str,
        account_id: u128,
    ) -> StoreFuture<'a, Result<Option<Account>, StoreError>> {
        Box::pin(async move { query::load_account(&self.database, group_id, account_id).await })
    }

    fn load_transfer<'a>(
        &'a self,
        group_id: &'a str,
        transfer_id: u128,
    ) -> StoreFuture<'a, Result<ColdTransferLookup, StoreError>> {
        Box::pin(async move { query::load_transfer(&self.database, group_id, transfer_id).await })
    }

    fn load_events_since<'a>(
        &'a self,
        group_id: &'a str,
        after_seq: u64,
        limit: usize,
    ) -> StoreFuture<'a, Result<Vec<LedgerCommitEvent>, StoreError>> {
        Box::pin(async move {
            query::load_events_since(&self.database, group_id, after_seq, limit).await
        })
    }

    fn save_snapshot<'a>(
        &'a self,
        group_id: &'a str,
        fence: u64,
        snapshot: &'a GroupSnapshot,
    ) -> StoreFuture<'a, Result<(), StoreError>> {
        Box::pin(async move { ops::save_snapshot(&self.database, group_id, fence, snapshot).await })
    }
}
