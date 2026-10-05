//! 为 kxed 提供 Tower Sessions lifecycle 与 HTTP pipeline 集成。

#![cfg_attr(docsrs, feature(doc_cfg))]

mod backend;
mod class;
mod config;
mod failure;
mod layer;
#[cfg(feature = "memory-store")]
mod memory;
mod metrics;
mod plugin;
mod reader;
#[cfg(feature = "redis")]
mod redis;
mod rotation;
mod store;
mod topology;

pub use backend::{LoadedRecord, SessionBackend, SessionClass, StoredRecord};
pub use class::{clear_authenticated, is_authenticated, mark_authenticated, AUTHENTICATED_KEY};
pub use config::{
    CookieProtection, SameSiteConfig, SessionAnonymousConfig, SessionConfig, SessionCookieConfig,
    SessionExpiry, SessionMemoryConfig,
};
pub use metrics::SessionMetrics;
pub use plugin::{SessionCapability, SessionPlugin};
pub use reader::SessionStoreHandle;
pub use rotation::cycle_id_keep_old;
pub use store::SessionRecords;
pub use topology::{SessionStoreLocality, SessionStoreScope};
pub use tower_sessions::{Expiry, Session, SessionStore};

#[cfg(feature = "memory-store")]
#[cfg_attr(docsrs, doc(cfg(feature = "memory-store")))]
pub use memory::MokaStore;
#[cfg(feature = "redis")]
#[cfg_attr(docsrs, doc(cfg(feature = "redis")))]
pub use redis::RedisStore;

/// 自定义 [`SessionBackend`] 用它的 `#[async_trait]`，应用不必再单独依赖 async-trait。
pub use async_trait;
pub use tower_sessions;

#[cfg(test)]
mod tests;
