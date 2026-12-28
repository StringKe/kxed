//! 跨服务持久化领域事件插件：基于 `crate::outbox`、Mesh 事件总线、幂等 Inbox 与历史重放。
//! 进程内事件使用 `kxed_runtime::event`，跨服务事务 Outbox/Inbox 与乱序水位裁决使用本插件。

mod bridge;
mod cleanup;
mod config;
mod consumer;
mod ctx;
mod error;
mod history;
mod plugin;
mod relay;
mod relay_buffer;
mod service;
pub mod store;
mod subscription;
mod tables;
mod transport;
mod types;

#[cfg(test)]
mod tests;

/// Mesh 跨服务领域事件投递内部 topic。
pub const MESH_TOPIC_EVENT: &str = "_kxed.domain_event.v1";
/// Mesh 历史事件重放触发内部 RPC。
pub const MESH_RPC_REPLAY: &str = "_kxed.domain_event.replay.v1";

pub use cleanup::{DomainEventsCleanup, DomainEventsCleanupReport};
pub use config::{DomainEventsCleanupConfig, DomainEventsConfig};
pub use consumer::{DomainEventDispatcher, SubscriptionHandle, SubscriptionRegistry};
pub use ctx::AppCtxDomainEvents;
pub use error::DomainEventError;
pub use history::{HistoryCursor, MAX_HISTORY_QUERY_LIMIT, OutboxHistoryPage, OutboxHistoryQuery};
pub use plugin::{DomainEventsCapability, DomainEventsPlugin};
pub use relay::OutboxRelay;
pub use service::DomainEvents;
pub use store::{CleanupLease, DomainEventStore, InboxCommit, MemoryDomainEventStore};
#[cfg(feature = "domain-events-sql")]
pub use store::{
    DOMAIN_INBOX_TABLE, DOMAIN_OUTBOX_TABLE, DOMAIN_WATERMARK_TABLE, SqlDomainEventStore,
    domain_events_migrations, domain_events_migrations_with_tables, insert_outbox_batch_in_tx,
    insert_outbox_batch_in_tx_with_table, insert_outbox_in_tx, insert_outbox_in_tx_with_table,
};
pub use tables::DomainEventTables;
#[cfg(feature = "domain-events-mesh")]
pub use transport::MeshDomainEventTransport;
pub use transport::{BridgedTransport, DomainEventTransport, NoopTransport, WebhookBridge};
pub use types::{
    DomainEventEnvelope, DomainEventRoute, InboxOutcome, InboxReceipt, InboxSkipReason,
    InboxStatsSnapshot, NewOutboxRecord, OutboxMeta, OutboxRecord, OutboxStatus, RelayTickReport,
    ReplayReport, ReplayRequest, SubscriptionMode, VersionedKey, WatermarkRecord,
    WatermarkSnapshot,
};
