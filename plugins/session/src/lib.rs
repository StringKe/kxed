//! 为 kxed 提供 Tower Sessions lifecycle 与 HTTP pipeline 集成。

mod config;
mod layer;
#[cfg(feature = "memory-store")]
mod memory;
mod metrics;
mod plugin;
mod reader;
mod store;
mod topology;

pub use config::{
    CookieProtection, SameSiteConfig, SessionConfig, SessionCookieConfig, SessionExpiry,
    SessionMemoryConfig,
};
pub use metrics::SessionMetrics;
pub use plugin::{SessionCapability, SessionPlugin};
pub use reader::SessionStoreHandle;
pub use topology::{SessionStoreLocality, SessionStoreScope};
pub use tower_sessions::{Expiry, Session, SessionStore};

#[cfg(feature = "memory-store")]
pub use memory::MokaStore;
#[cfg(feature = "redis")]
pub use tower_sessions_redis_store::RedisStore;

pub use tower_sessions;

#[cfg(test)]
mod tests;
