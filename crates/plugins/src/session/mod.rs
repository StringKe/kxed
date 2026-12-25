//! HTTP Cookie 会话生命周期、多后端存储、同步器令牌 CSRF 与同会话并发锁插件。

mod commands;
mod config;
mod cookie_keys;
mod csrf;
mod ctx;
mod error;
mod flash;
mod handle;
mod key;
mod layer;
#[cfg(feature = "session-lease")]
#[cfg_attr(docsrs, doc(cfg(feature = "session-lease")))]
pub mod lease;
mod lock;
mod metrics;
pub(crate) mod overrides;
mod plugin;
pub(crate) mod sso_url;
mod store;
mod tables;
mod topology;
mod trace;

pub use config::{
    CookieProtection, SameSiteConfig, SessionAnonymousConfig, SessionBackendKind, SessionConfig,
    SessionCookieConfig, SessionExpiry, SessionMemoryConfig,
};
#[cfg(feature = "fuzz")]
#[doc(hidden)]
pub use cookie_keys::fuzz_entry;
pub use csrf::{
    CSRF_HEADER, CSRF_SESSION_KEY, CsrfError, CsrfToken, RequireCsrfHeader, csrf_token, verify_csrf,
};
pub use ctx::AppCtxSession;
pub use error::SessionError;
pub use flash::FlashedInput;
pub use handle::Session;
pub use key::{ParseSessionKeyError, SessionKey};
pub use layer::class::{
    AUTHENTICATED_KEY, PERSIST_UNTIL_KEY, clear_authenticated, is_authenticated,
    mark_authenticated, persist_until,
};
pub use layer::rotation::cycle_id_keep_old;
#[cfg(feature = "session-lease")]
#[cfg_attr(docsrs, doc(cfg(feature = "session-lease")))]
pub use lease::{
    AppCtxDeviceLease, DeviceLease, DeviceLeaseCapability, DeviceLeaseError, DeviceLeasePlugin,
    Lease,
};
pub use lock::{SessionBlock, SessionBlockService, session_block};
pub use metrics::{SessionBackendOperation, SessionMetrics};
pub use plugin::{SessionCapability, SessionPlugin};
pub use store::backend::{LoadedRecord, SessionBackend, SessionClass, StoredRecord};
#[cfg(feature = "auth-session")]
pub(crate) use store::cookie::VerifiedCookie;
pub use store::memory::MemorySessionStore;
pub use store::reader::SessionReader;

pub use store::SessionRecords;
pub use tables::SessionTables;
pub use topology::{SessionStoreLocality, SessionStoreScope};
pub use tower_sessions_core::{Expiry, SessionStore};

#[cfg(feature = "session-redis")]
#[cfg_attr(docsrs, doc(cfg(feature = "session-redis")))]
pub use store::redis::RedisSessionStore;
#[cfg(any(feature = "session-sql", all(feature = "session", feature = "seaorm")))]
#[cfg_attr(
    docsrs,
    doc(cfg(any(feature = "session-sql", all(feature = "session", feature = "seaorm"))))
)]
pub use store::sql::SqlSessionStore;
#[cfg(all(
    any(feature = "session-sql", all(feature = "session", feature = "seaorm")),
    feature = "seaorm-migration"
))]
#[cfg_attr(
    docsrs,
    doc(cfg(all(
        any(feature = "session-sql", all(feature = "session", feature = "seaorm")),
        feature = "seaorm-migration"
    )))
)]
pub use store::sql::{session_migrations, session_migrations_with_tables};

pub use tower_sessions_core;

#[cfg(test)]
mod tests;

#[cfg(doctest)]
mod readme_examples {}
