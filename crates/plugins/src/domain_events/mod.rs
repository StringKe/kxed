//! 跨服务事务 Outbox（`kxed_domain_outbox`）+ Mesh 事件总线 + 幂等 Inbox（`kxed_domain_inbox`）+ 历史重放官方插件。

mod config;
mod consumer;
mod ctx;
mod error;
mod plugin;
mod relay;
mod service;
pub mod store;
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
    domain_events_migrations, insert_outbox_in_tx, SqlDomainEventStore, DOMAIN_INBOX_TABLE,
    DOMAIN_OUTBOX_TABLE, DOMAIN_WATERMARK_TABLE,
};
pub use store::{DomainEventStore, InboxCommit, MemoryDomainEventStore};
#[cfg(feature = "domain-events-mesh")]
pub use transport::MeshDomainEventTransport;
pub use transport::{BridgedTransport, DomainEventTransport, NoopTransport, WebhookBridge};
pub use types::{
    DomainEventEnvelope, DomainEventRoute, InboxOutcome, NewOutboxRecord, OutboxMeta, OutboxRecord,
    OutboxStatus, RelayTickReport, ReplayReport, ReplayRequest, VersionedKey, WatermarkRecord,
};
