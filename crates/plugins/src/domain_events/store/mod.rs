#[cfg(feature = "domain-events-sql")]
mod columns;
#[cfg(feature = "domain-events-sql")]
mod comments;
#[cfg(feature = "domain-events-sql")]
mod history_migration;
mod memory;
#[cfg(feature = "domain-events-sql")]
mod partition_migration;
#[cfg(feature = "domain-events-sql")]
mod schema;
#[cfg(feature = "domain-events-sql")]
mod sql;
#[cfg(feature = "domain-events-sql")]
mod sql_history;
#[cfg(feature = "domain-events-sql")]
mod sql_inbox;
#[cfg(feature = "domain-events-sql")]
mod sql_query;

pub use memory::MemoryDomainEventStore;
#[cfg(feature = "domain-events-sql")]
pub use schema::{
    DOMAIN_INBOX_TABLE, DOMAIN_OUTBOX_TABLE, DOMAIN_WATERMARK_TABLE, domain_events_migrations,
    domain_events_migrations_with_tables,
};
#[cfg(feature = "domain-events-sql")]
pub use sql::{
    SqlDomainEventStore, insert_outbox_batch_in_tx, insert_outbox_batch_in_tx_with_table,
    insert_outbox_in_tx, insert_outbox_in_tx_with_table,
};

use crate::domain_events::error::DomainEventError;
use crate::domain_events::history::{OutboxHistoryPage, OutboxHistoryQuery};
#[cfg(feature = "domain-events-sql")]
use crate::domain_events::types::DomainEventEnvelope;
use crate::domain_events::types::{
    InboxOutcome, NewOutboxRecord, OutboxRecord, VersionedKey, WatermarkRecord,
};
use futures_util::future::BoxFuture;

#[cfg(feature = "domain-events-sql")]
pub(crate) type InboxTxBusinessWrite<'a> = Box<
    dyn for<'tx> FnOnce(
            &'tx sea_orm::DatabaseTransaction,
        ) -> BoxFuture<'tx, Result<(), DomainEventError>>
        + Send
        + 'a,
>;

/// Inbox 写入与版本水位记录参数。
#[derive(Clone, Debug)]
pub struct InboxCommit {
    pub consumer_group: String,
    pub source_service: String,
    pub event_id: String,
    pub event_name: String,
    pub outcome: InboxOutcome,
    pub versioned_key: Option<VersionedKey>,
    pub processed_at_ms: i64,
}

/// 领域事件清理任务的多实例互斥租约句柄。
/// 调用 [`Self::release`] 可异步优雅释放数据库会话锁；若被直接丢弃，同步清理回调仍会立即释放本地锁。
pub struct CleanupLease {
    on_drop: Option<Box<dyn FnOnce() + Send>>,
    on_release: Option<Box<dyn FnOnce() -> BoxFuture<'static, ()> + Send>>,
}

impl CleanupLease {
    /// 构造无需额外释放动作的空租约（供默认 trait 实现使用）。
    pub fn noop() -> Self {
        Self {
            on_drop: None,
            on_release: None,
        }
    }

    #[cfg(feature = "domain-events-sql")]
    pub(crate) fn with_callbacks(
        on_drop: impl FnOnce() + Send + 'static,
        on_release: impl FnOnce() -> BoxFuture<'static, ()> + Send + 'static,
    ) -> Self {
        Self {
            on_drop: Some(Box::new(on_drop)),
            on_release: Some(Box::new(on_release)),
        }
    }

    pub(crate) fn with_drop(on_drop: impl FnOnce() + Send + 'static) -> Self {
        Self {
            on_drop: Some(Box::new(on_drop)),
            on_release: None,
        }
    }

    /// 异步释放互斥租约（包含远端数据库会话锁与本地锁）。
    pub async fn release(mut self) {
        if let Some(release) = self.on_release.take() {
            release().await;
        }
        if let Some(drop_cb) = self.on_drop.take() {
            drop_cb();
        }
    }
}

impl Drop for CleanupLease {
    fn drop(&mut self) {
        if let Some(drop_cb) = self.on_drop.take() {
            drop_cb();
        }
    }
}

/// 跨服务领域事件 Outbox / Inbox / Watermark 存储抽象。
pub trait DomainEventStore: Send + Sync {
    /// 是否为进程内存储（例如 [`MemoryDomainEventStore`]）；多进程拓扑下由 `domain_events` 本地数据面守卫拦截。
    fn is_process_local(&self) -> bool {
        false
    }

    /// 进程内存储判定：`Ok(true)` 确定进程内，`Ok(false)` 确定共享，`Err(reason)` 无法确认（如 SQLite 探测超时）。
    fn check_process_local(&self) -> Result<bool, String> {
        Ok(self.is_process_local())
    }

    /// 返回当前存储绑定的 SQL Outbox 物理表名；非 SQL 存储返回 `None`。
    #[cfg(feature = "domain-events-sql")]
    fn sql_outbox_table(&self) -> Option<&str> {
        None
    }

    fn insert_outbox(
        &self,
        record: NewOutboxRecord,
    ) -> BoxFuture<'_, Result<OutboxRecord, DomainEventError>>;

    fn claim_outbox(
        &self,
        owner: &str,
        now_ms: i64,
        lease_until_ms: i64,
        limit: u32,
    ) -> BoxFuture<'_, Result<Vec<OutboxRecord>, DomainEventError>>;

    fn mark_sent(
        &self,
        owner: &str,
        id: i64,
        sent_at_ms: i64,
    ) -> BoxFuture<'_, Result<bool, DomainEventError>>;

    /// 批量标记当前持有者已投递成功的 Outbox 记录，返回实际更新的行数。
    /// 默认实现逐条调用 [`Self::mark_sent`]，保证内存存储与自定义存储兼容。
    fn mark_sent_batch(
        &self,
        owner: &str,
        ids: &[i64],
        sent_at_ms: i64,
    ) -> BoxFuture<'_, Result<u64, DomainEventError>> {
        let owner = owner.to_owned();
        let ids = ids.to_vec();
        Box::pin(async move {
            let mut updated = 0_u64;
            for id in ids {
                if self.mark_sent(&owner, id, sent_at_ms).await? {
                    updated += 1;
                }
            }
            Ok(updated)
        })
    }

    fn reschedule(
        &self,
        owner: &str,
        id: i64,
        next_attempt_at_ms: i64,
        error: &str,
    ) -> BoxFuture<'_, Result<bool, DomainEventError>>;

    fn mark_dead_letter(
        &self,
        owner: &str,
        id: i64,
        error: &str,
    ) -> BoxFuture<'_, Result<bool, DomainEventError>>;

    fn surrender_leases(
        &self,
        owner: &str,
        now_ms: i64,
    ) -> BoxFuture<'_, Result<u64, DomainEventError>>;

    /// 释放指定记录中仍由 `owner` 持有的租约并退回 `attempts`，供同顺序键前序失败时立即让出后续记录使用。
    fn release_claimed_leases(
        &self,
        owner: &str,
        ids: &[i64],
    ) -> BoxFuture<'_, Result<u64, DomainEventError>> {
        let _ = (owner, ids);
        Box::pin(async { Ok(0) })
    }

    fn list_dead_letters(
        &self,
        limit: u32,
    ) -> BoxFuture<'_, Result<Vec<OutboxRecord>, DomainEventError>>;

    fn retry_dead_letter(
        &self,
        event_id: &str,
        now_ms: i64,
    ) -> BoxFuture<'_, Result<bool, DomainEventError>>;

    fn retry_all_dead_letters(&self, now_ms: i64) -> BoxFuture<'_, Result<u64, DomainEventError>>;

    fn list_sent_for_replay(
        &self,
        event_name: &str,
        from_occurred_at_ms: Option<i64>,
        to_occurred_at_ms: Option<i64>,
        limit: u32,
    ) -> BoxFuture<'_, Result<Vec<OutboxRecord>, DomainEventError>>;

    /// 按事件名、状态、发生时间区间、实体键前缀与游标只读分页查询历史 Outbox 事件。
    fn query_outbox_history(
        &self,
        query: OutboxHistoryQuery,
    ) -> BoxFuture<'_, Result<OutboxHistoryPage, DomainEventError>> {
        let _ = query;
        Box::pin(async { Err(DomainEventError::Unavailable) })
    }

    fn has_inbox_event(
        &self,
        consumer_group: &str,
        source_service: &str,
        event_id: &str,
    ) -> BoxFuture<'_, Result<bool, DomainEventError>>;

    fn get_watermark(
        &self,
        consumer_group: &str,
        entity_key: &str,
    ) -> BoxFuture<'_, Result<Option<WatermarkRecord>, DomainEventError>>;

    /// 原子记录 Inbox 去重条目并按需推进实体版本水位；若唯一键已存在返回 `false`。
    fn commit_inbox(&self, commit: InboxCommit) -> BoxFuture<'_, Result<bool, DomainEventError>>;

    /// 在单个数据库事务内原子完成 Inbox 抢占、版本水位校验与业务 SQL 写入；非 SQL 存储返回 `Unavailable`。
    #[cfg(feature = "domain-events-sql")]
    fn execute_inbox_tx<'a>(
        &'a self,
        _consumer_group: &'a str,
        _envelope: &'a DomainEventEnvelope,
        _versioned_key: Option<VersionedKey>,
        _business_write: InboxTxBusinessWrite<'a>,
    ) -> BoxFuture<'a, Result<InboxOutcome, DomainEventError>> {
        Box::pin(async { Err(DomainEventError::Unavailable) })
    }

    /// 尝试获取多实例按期清理互斥租约；返回 `Ok(None)` 表示已有其他实例正在执行清理。
    fn acquire_cleanup_lease(
        &self,
        owner: &str,
        now_ms: i64,
        lease_until_ms: i64,
    ) -> BoxFuture<'_, Result<Option<CleanupLease>, DomainEventError>> {
        let _ = (owner, now_ms, lease_until_ms);
        Box::pin(async { Ok(Some(CleanupLease::noop())) })
    }

    /// 删除一批已发送（`status = 'sent'`）且早于 `cutoff_ms` 的 Outbox 记录，返回删除行数。
    fn delete_expired_outbox_batch(
        &self,
        cutoff_ms: i64,
        limit: u32,
    ) -> BoxFuture<'_, Result<u64, DomainEventError>> {
        let _ = (cutoff_ms, limit);
        Box::pin(async { Ok(0) })
    }

    /// 删除一批处理时刻早于 `cutoff_ms` 的 Inbox 幂等记录，返回删除行数。
    fn delete_expired_inbox_batch(
        &self,
        cutoff_ms: i64,
        limit: u32,
    ) -> BoxFuture<'_, Result<u64, DomainEventError>> {
        let _ = (cutoff_ms, limit);
        Box::pin(async { Ok(0) })
    }

    /// 删除一批最近更新时刻早于 `cutoff_ms` 的实体版本水位记录，返回删除行数。
    fn delete_expired_watermark_batch(
        &self,
        cutoff_ms: i64,
        limit: u32,
    ) -> BoxFuture<'_, Result<u64, DomainEventError>> {
        let _ = (cutoff_ms, limit);
        Box::pin(async { Ok(0) })
    }
}

/// 计算事件的有效顺序键：`partition_key`（非空）-> `entity_key`（非空）-> `event_id`。
pub(crate) fn effective_ordering_key<'a>(
    partition_key: &'a str,
    entity_key: Option<&'a str>,
    event_id: &'a str,
) -> &'a str {
    if !partition_key.trim().is_empty() {
        partition_key
    } else if let Some(entity) = entity_key.filter(|k| !k.trim().is_empty()) {
        entity
    } else {
        event_id
    }
}

/// 判定新事件版本是否严格旧于已有水位。
pub(crate) fn is_stale_version(
    incoming_version: u32,
    incoming_updated_at_ms: i64,
    existing: &WatermarkRecord,
) -> bool {
    (incoming_version, incoming_updated_at_ms)
        < (existing.schema_version, existing.source_updated_at_ms)
}
