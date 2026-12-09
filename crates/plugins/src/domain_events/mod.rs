//! 跨服务持久化领域事件插件：基于共享 `crate::outbox` 底座（`kxed_domain_outbox`）+ Mesh 事件总线 + 幂等 Inbox（`kxed_domain_inbox`）+ 历史重放。
//!
//! 与进程内事件总线 `kxed_runtime::event` 构成清晰的两层事件体系：
//! - 进程内发布/订阅（含同库 `#[on(E, durable)]` 持久化订阅）：使用 `kxed_runtime::event`；
//! - 跨服务/跨实例事务 Outbox、幂等 Inbox、乱序水位裁决与历史重放：使用本插件。

mod config;
mod consumer;
mod ctx;
mod error;
mod plugin;
mod relay;
mod service;
pub mod store;
mod tables;
mod transport;
mod types;

#[cfg(test)]
mod tests;

/// Mesh 跨服务领域事件投递内部 topic。
pub const MESH_TOPIC_EVENT: &str = "_kxed.domain_event.v1";
/// Mesh 历史事件重放触发内部 RPC。
pub const MESH_RPC_REPLAY: &str = "_kxed.domain_event.replay.v1";

pub use config::DomainEventsConfig;
pub use consumer::{DomainEventDispatcher, SubscriptionRegistry};
pub use ctx::AppCtxDomainEvents;
pub use error::DomainEventError;
pub use plugin::{DomainEventsCapability, DomainEventsPlugin};
pub use relay::OutboxRelay;
pub use service::DomainEvents;
#[cfg(feature = "domain-events-sql")]
pub use store::{
    domain_events_migrations, domain_events_migrations_with_tables, insert_outbox_in_tx,
    insert_outbox_in_tx_with_table, SqlDomainEventStore, DOMAIN_INBOX_TABLE, DOMAIN_OUTBOX_TABLE,
    DOMAIN_WATERMARK_TABLE,
};
pub use store::{DomainEventStore, InboxCommit, MemoryDomainEventStore};
pub use tables::DomainEventTables;
#[cfg(feature = "domain-events-mesh")]
pub use transport::MeshDomainEventTransport;
pub use transport::{BridgedTransport, DomainEventTransport, NoopTransport, WebhookBridge};
pub use types::{
    DomainEventEnvelope, DomainEventRoute, InboxOutcome, NewOutboxRecord, OutboxMeta, OutboxRecord,
    OutboxStatus, RelayTickReport, ReplayReport, ReplayRequest, VersionedKey, WatermarkRecord,
};
