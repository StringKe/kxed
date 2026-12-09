mod memory;
#[cfg(feature = "domain-events-sql")]
mod schema;
#[cfg(feature = "domain-events-sql")]
mod sql;
#[cfg(feature = "domain-events-sql")]
mod sql_inbox;
#[cfg(feature = "domain-events-sql")]
mod sql_query;

pub use memory::MemoryDomainEventStore;
#[cfg(feature = "domain-events-sql")]
pub use schema::{
    domain_events_migrations, domain_events_migrations_with_tables, DOMAIN_INBOX_TABLE,
    DOMAIN_OUTBOX_TABLE, DOMAIN_WATERMARK_TABLE,
};
#[cfg(feature = "domain-events-sql")]
pub use sql::{insert_outbox_in_tx, insert_outbox_in_tx_with_table, SqlDomainEventStore};

use crate::domain_events::error::DomainEventError;
use crate::domain_events::types::{
    InboxOutcome, NewOutboxRecord, OutboxRecord, VersionedKey, WatermarkRecord,
};
use futures_util::future::BoxFuture;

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

/// 跨服务领域事件 Outbox / Inbox / Watermark 存储抽象。
pub trait DomainEventStore: Send + Sync {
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
