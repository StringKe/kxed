//! 为 kxed 提供 Tower Sessions lifecycle 与 HTTP pipeline 集成。

#![cfg_attr(docsrs, feature(doc_cfg))]

#[cfg(any(feature = "storage-postgres", feature = "storage-mysql"))]
const _: () = sqlx_core::REQUIRES_KXED_PATCH_CRATES_IO_IN_ROOT_CARGO_TOML; // 上游 sqlx-core 没有这个常量：漏配 [patch.crates-io] 时在这里编译失败。

mod backend;
mod class;
mod commands;
mod config;
mod cookie_keys;
mod csrf;
mod ctx;
mod error;
mod failure;
mod flash;
mod handle;
mod key;
mod layer;
mod lock;
mod memory;
mod metrics;
mod plugin;
mod reader;
#[cfg(feature = "storage-redis")]
mod redis;
mod rotation;
mod select;
#[cfg(feature = "storage-sql")]
mod sql;
mod store;
mod topology;

pub use backend::{LoadedRecord, SessionBackend, SessionClass, StoredRecord};
pub use class::{
    clear_authenticated, is_authenticated, mark_authenticated, persist_until, AUTHENTICATED_KEY,
    PERSIST_UNTIL_KEY,
};
pub use config::{
    CookieProtection, SameSiteConfig, SessionAnonymousConfig, SessionBackendKind, SessionConfig,
    SessionCookieConfig, SessionExpiry, SessionMemoryConfig,
};
#[cfg(feature = "fuzz")]
#[doc(hidden)]
pub use cookie_keys::fuzz_entry;
pub use csrf::{
    csrf_token, verify_csrf, CsrfError, CsrfToken, RequireCsrfHeader, CSRF_HEADER, CSRF_SESSION_KEY,
};
pub use ctx::AppCtxSession;
pub use error::SessionError;
pub use flash::FlashedInput;
pub use handle::Session;
pub use key::{ParseSessionKeyError, SessionKey};
pub use lock::{session_block, SessionBlock, SessionBlockService};
pub use memory::MemorySessionStore;
pub use metrics::{SessionBackendOperation, SessionMetrics};
pub use plugin::{SessionCapability, SessionPlugin};
pub use reader::SessionReader;
pub use rotation::cycle_id_keep_old;
pub use store::SessionRecords;
pub use topology::{SessionStoreLocality, SessionStoreScope};
pub use tower_sessions::{Expiry, SessionStore};

#[cfg(feature = "storage-redis")]
#[cfg_attr(docsrs, doc(cfg(feature = "storage-redis")))]
pub use redis::RedisSessionStore;
#[cfg(feature = "storage-sql")]
#[cfg_attr(docsrs, doc(cfg(feature = "storage-sql")))]
pub use sql::SqlSessionStore;

pub use tower_sessions;

#[cfg(test)]
mod tests;

#[cfg(doctest)]
#[doc = include_str!("../README.md")]
mod readme_examples {}
