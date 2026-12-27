//! 账本持久化存储抽象（`LedgerStore`）与内存、本地 WAL、SQL 三类后端实现。

mod error;
mod memory;
#[cfg(feature = "storage-sql")]
pub mod sql;
mod state;
#[cfg(test)]
mod tests;
mod types;
pub mod wal;

use std::future::Future;
use std::pin::Pin;

use crate::core::{Account, CommittedBatch};

pub use error::StoreError;
pub use memory::MemoryLedgerStore;
#[cfg(feature = "storage-sql")]
pub use sql::SqlLedgerStore;
pub use types::{ColdTransferLookup, CommitReceipt, GroupSnapshot, GroupState, LedgerCommitEvent};
pub use wal::LocalWalStore;

/// Object-safe 异步返回类型，允许运行时以 `Arc<dyn LedgerStore>` 统一持有任意后端。
pub type StoreFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// 复式账本分组持久化存储契约：支持 Fencing 认领、原子批提交、冷数据回查、事件拉取与快照检查点。
pub trait LedgerStore: Send + Sync {
    /// 是否为进程内存储（例如 [`MemoryLedgerStore`] 或 [`LocalWalStore`]）；多进程拓扑下由 `ledger` 本地数据面守卫拦截。
    fn is_process_local(&self) -> bool {
        false
    }

    /// 进程内存储判定：`Ok(true)` 确定进程内，`Ok(false)` 确定共享，`Err(reason)` 无法确认。
    fn check_process_local(&self) -> Result<bool, String> {
        Ok(self.is_process_local())
    }

    /// 以 `fence >= current` 条件认领分片归属，返回当前 `commit_seq` 及待重放快照与尾部事件。
    fn claim_group<'a>(
        &'a self,
        group_id: &'a str,
        fence: u64,
    ) -> StoreFuture<'a, Result<GroupState, StoreError>>;

    /// 校验 `fence` 未被抢占后原子落盘本批增量，批内已存在流水按 `ON CONFLICT DO NOTHING` 去重隔离不连坐。
    fn commit_batch<'a>(
        &'a self,
        group_id: &'a str,
        fence: u64,
        batch: &'a CommittedBatch,
    ) -> StoreFuture<'a, Result<CommitReceipt, StoreError>>;

    /// 冷账户按需回查。
    fn load_account<'a>(
        &'a self,
        group_id: &'a str,
        account_id: u128,
    ) -> StoreFuture<'a, Result<Option<Account>, StoreError>>;

    /// 冷单按需回查，同时返回原单快照、累计已退金额、预留状态与墓碑记录。
    fn load_transfer<'a>(
        &'a self,
        group_id: &'a str,
        transfer_id: u128,
    ) -> StoreFuture<'a, Result<ColdTransferLookup, StoreError>>;

    /// 按单调递增 `commit_seq` 拉取事件流，供 Outbox 消费与切日对账使用。
    fn load_events_since<'a>(
        &'a self,
        group_id: &'a str,
        after_seq: u64,
        limit: usize,
    ) -> StoreFuture<'a, Result<Vec<LedgerCommitEvent>, StoreError>>;

    /// 保存分组检查点快照，加速重启恢复并截断历史 WAL。
    fn save_snapshot<'a>(
        &'a self,
        group_id: &'a str,
        fence: u64,
        snapshot: &'a GroupSnapshot,
    ) -> StoreFuture<'a, Result<(), StoreError>>;
}
