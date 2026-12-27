//! 基于 `kxed-plugins::seaorm` 的 SQL 账本存储后端，兼容 SQLite、PostgreSQL、MySQL 与 TiDB。

mod codec;
mod dml;
mod migration;
mod ops;
mod query;
mod schema;
mod snapshot;
mod tables;

pub use migration::{ledger_migrations, ledger_migrations_with_tables};
pub use tables::{LedgerTables, LedgerTablesError};

use kxed_plugins::seaorm::sea_orm::{DatabaseConnection, DatabaseConnectionType};
use kxed_plugins::seaorm::sea_orm_migration::MigrationTrait;

use crate::core::{Account, CommittedBatch};

use super::error::StoreError;
use super::types::{
    ColdTransferLookup, CommitReceipt, GroupSnapshot, GroupState, LedgerCommitEvent,
};
use super::{LedgerStore, StoreFuture};

/// 基于 SeaORM [`DatabaseConnection`] 的 SQL [`LedgerStore`] 实现。
#[derive(Clone)]
pub struct SqlLedgerStore {
    database: DatabaseConnection,
    tables: LedgerTables,
}

impl std::fmt::Debug for SqlLedgerStore {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SqlLedgerStore")
            .field("backend", &self.database.get_database_backend())
            .field("tables", &self.tables)
            .finish()
    }
}

impl SqlLedgerStore {
    /// 基于已连接的 [`DatabaseConnection`] 构造 SQL 存储后端（默认表名前缀 `kxed_ledger_*`）。
    pub fn new(database: DatabaseConnection) -> Result<Self, StoreError> {
        if matches!(database.inner, DatabaseConnectionType::Disconnected) {
            return Err(StoreError::Unavailable(
                "ledger sql store requires a connected database".to_owned(),
            ));
        }
        Ok(Self {
            database,
            tables: LedgerTables::default(),
        })
    }

    /// 按统一前缀覆写 5 张核心表名（如 `"app"` -> `app_ledger_groups` 等）；前缀非法时返回错误。
    pub fn with_table_prefix(self, prefix: &str) -> Result<Self, StoreError> {
        let tables = LedgerTables::with_prefix(prefix)
            .map_err(|err| StoreError::Unavailable(err.to_string()))?;
        self.with_tables(tables)
    }

    /// 覆写当前存储使用的 5 张核心表名；表名不合法或重复时返回错误。
    pub fn with_tables(mut self, tables: LedgerTables) -> Result<Self, StoreError> {
        tables
            .validate()
            .map_err(|err| StoreError::Unavailable(err.to_string()))?;
        self.tables = tables;
        Ok(self)
    }

    /// 返回当前存储绑定的表名配置。
    pub fn tables(&self) -> &LedgerTables {
        &self.tables
    }

    /// 返回使用默认表名的托管 SeaORM 迁移集合。
    pub fn migrations() -> Vec<Box<dyn MigrationTrait>> {
        ledger_migrations()
    }

    /// 返回使用指定表名配置的托管 SeaORM 迁移集合。
    pub fn migrations_with_tables(tables: LedgerTables) -> Vec<Box<dyn MigrationTrait>> {
        ledger_migrations_with_tables(tables)
    }

    /// 幂等初始化账本所需的 5 张核心表与索引。
    pub async fn ensure_schema(&self) -> Result<(), StoreError> {
        schema::ensure_schema(&self.database, &self.tables).await
    }
}

impl LedgerStore for SqlLedgerStore {
    fn is_process_local(&self) -> bool {
        kxed_plugins::seaorm::is_connection_process_local(&self.database)
    }

    fn check_process_local(&self) -> Result<bool, String> {
        kxed_plugins::seaorm::check_connection_process_local(&self.database)
    }

    fn claim_group<'a>(
        &'a self,
        group_id: &'a str,
        fence: u64,
    ) -> StoreFuture<'a, Result<GroupState, StoreError>> {
        Box::pin(
            async move { ops::claim_group(&self.database, &self.tables, group_id, fence).await },
        )
    }

    fn commit_batch<'a>(
        &'a self,
        group_id: &'a str,
        fence: u64,
        batch: &'a CommittedBatch,
    ) -> StoreFuture<'a, Result<CommitReceipt, StoreError>> {
        Box::pin(async move {
            ops::commit_batch(&self.database, &self.tables, group_id, fence, batch).await
        })
    }

    fn load_account<'a>(
        &'a self,
        group_id: &'a str,
        account_id: u128,
    ) -> StoreFuture<'a, Result<Option<Account>, StoreError>> {
        Box::pin(async move {
            query::load_account(&self.database, &self.tables, group_id, account_id).await
        })
    }

    fn load_transfer<'a>(
        &'a self,
        group_id: &'a str,
        transfer_id: u128,
    ) -> StoreFuture<'a, Result<ColdTransferLookup, StoreError>> {
        Box::pin(async move {
            query::load_transfer(&self.database, &self.tables, group_id, transfer_id).await
        })
    }

    fn load_events_since<'a>(
        &'a self,
        group_id: &'a str,
        after_seq: u64,
        limit: usize,
    ) -> StoreFuture<'a, Result<Vec<LedgerCommitEvent>, StoreError>> {
        Box::pin(async move {
            query::load_events_since(&self.database, &self.tables, group_id, after_seq, limit).await
        })
    }

    fn save_snapshot<'a>(
        &'a self,
        group_id: &'a str,
        fence: u64,
        snapshot: &'a GroupSnapshot,
    ) -> StoreFuture<'a, Result<(), StoreError>> {
        Box::pin(async move {
            snapshot::save_snapshot(&self.database, &self.tables, group_id, fence, snapshot).await
        })
    }
}

#[cfg(test)]
mod custom_prefix_tests {
    use std::sync::Arc;

    use kxed_plugins::seaorm::sea_orm::{ConnectionTrait, Database, DbBackend, Statement};

    use crate::core::{
        Account, AccountFlags, CommittedBatch, CommittedTransfer, RefundDelta, ResolvedPending,
        TombstoneRecord, Transfer, TransferFlags, TransferStatus,
    };

    use super::{GroupSnapshot, LedgerStore, LedgerTables, SqlLedgerStore};

    #[tokio::test]
    async fn custom_prefix_tables_support_full_lifecycle_without_default_tables() {
        let db = Database::connect("sqlite::memory:").await.unwrap();
        let tables = LedgerTables::with_prefix("wallet").unwrap();
        let store = SqlLedgerStore::new(db.clone())
            .unwrap()
            .with_table_prefix("wallet")
            .unwrap();
        assert_eq!(store.tables(), &tables);
        assert!(
            SqlLedgerStore::new(db.clone())
                .unwrap()
                .with_table_prefix("1bad")
                .is_err()
        );
        store.ensure_schema().await.unwrap();
        store.ensure_schema().await.unwrap();

        let dyn_store: Arc<dyn LedgerStore> = Arc::new(store);
        let group = "shard-custom";
        let state = dyn_store.claim_group(group, 1).await.unwrap();
        assert_eq!(state.fence, 1);
        assert_eq!(state.commit_seq, 0);

        let acc = Account {
            id: 10,
            ledger: 1,
            code: 100,
            flags: AccountFlags::default(),
            debits_pending: 0,
            debits_posted: 100,
            credits_pending: 0,
            credits_posted: 500,
            user_data_128: 0,
            user_data_64: 0,
            user_data_32: 0,
            timestamp: 1_000,
        };
        let tx = Transfer {
            id: 200,
            debit_account_id: 10,
            credit_account_id: 20,
            amount: 100,
            pending_id: 0,
            user_data_128: 0,
            user_data_64: 0,
            user_data_32: 0,
            timeout_ms: 0,
            ledger: 1,
            code: 1,
            flags: TransferFlags::default(),
            timestamp: 1_000,
        };
        let batch = CommittedBatch {
            timestamp_ms: 1_000,
            accounts: vec![acc],
            transfers: vec![CommittedTransfer {
                transfer: tx,
                effective_amount: 100,
                status: TransferStatus::Posted,
            }],
            tombstones: vec![TombstoneRecord {
                target_transfer_id: 300,
                void_transfer_id: 301,
                timestamp_ms: 1_000,
            }],
            refund_deltas: vec![RefundDelta {
                original_transfer_id: 200,
                refunded_total: 25,
            }],
            resolved_pendings: vec![ResolvedPending {
                pending_transfer_id: 200,
                resolver_transfer_id: 201,
                posted: true,
                effective_amount: 100,
            }],
        };
        let receipt = dyn_store.commit_batch(group, 1, &batch).await.unwrap();
        assert_eq!(receipt.commit_seq, 1);
        assert_eq!(receipt.committed_transfer_ids, vec![200]);

        let loaded_acc = dyn_store.load_account(group, 10).await.unwrap().unwrap();
        assert_eq!(loaded_acc.credits_posted, 500);
        let lookup = dyn_store.load_transfer(group, 200).await.unwrap();
        assert!(lookup.transfer.is_some());
        assert_eq!(lookup.refunded_amount, 25);
        let tomb_lookup = dyn_store.load_transfer(group, 300).await.unwrap();
        assert!(tomb_lookup.tombstone.is_some());

        let events = dyn_store.load_events_since(group, 0, 10).await.unwrap();
        assert_eq!(events.len(), 1);

        let snap = GroupSnapshot {
            group_id: group.to_owned(),
            commit_seq: 1,
            timestamp_ms: 1_000,
            accounts: vec![acc],
            transfers: Vec::new(),
            tombstones: Vec::new(),
            refunded_totals: Vec::new(),
        };
        dyn_store.save_snapshot(group, 1, &snap).await.unwrap();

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
        for expected in [
            &tables.groups,
            &tables.accounts,
            &tables.events,
            &tables.transfers,
            &tables.tombstones,
        ] {
            assert!(names.contains(expected), "{names:?}");
        }
        assert!(
            !names.iter().any(|n| n.starts_with("kxed_ledger_")),
            "{names:?}"
        );
    }
}
