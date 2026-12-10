#[cfg(feature = "session-redis")]
#[cfg_attr(docsrs, doc(cfg(feature = "session-redis")))]
pub use kxed_plugins::session::RedisSessionStore;
#[cfg(any(
    feature = "session-sql",
    feature = "seaorm-sqlite",
    feature = "seaorm-postgres",
    feature = "seaorm-mysql"
))]
#[cfg_attr(
    docsrs,
    doc(cfg(any(
        feature = "session-sql",
        feature = "seaorm-sqlite",
        feature = "seaorm-postgres",
        feature = "seaorm-mysql"
    )))
)]
pub use kxed_plugins::session::SqlSessionStore;
pub use kxed_plugins::session::{
    clear_authenticated, csrf_token, cycle_id_keep_old, is_authenticated, mark_authenticated,
    persist_until, session_block, tower_sessions, verify_csrf, AppCtxSession, CookieProtection,
    CsrfError, CsrfToken, Expiry, FlashedInput, LoadedRecord, MemorySessionStore,
    ParseSessionKeyError, RequireCsrfHeader, SameSiteConfig, Session, SessionAnonymousConfig,
    SessionBackend, SessionBackendKind, SessionBackendOperation, SessionBlock, SessionBlockService,
    SessionCapability, SessionClass, SessionConfig, SessionCookieConfig, SessionError,
    SessionExpiry, SessionKey, SessionMemoryConfig, SessionMetrics, SessionPlugin, SessionReader,
    SessionRecords, SessionStore, SessionStoreLocality, SessionStoreScope, SessionTables,
    StoredRecord, AUTHENTICATED_KEY, CSRF_HEADER, CSRF_SESSION_KEY, PERSIST_UNTIL_KEY,
};
#[cfg(feature = "session-lease")]
#[cfg_attr(docsrs, doc(cfg(feature = "session-lease")))]
pub use kxed_plugins::session::{
    lease, AppCtxDeviceLease, DeviceLease, DeviceLeaseCapability, DeviceLeaseError,
    DeviceLeasePlugin, Lease,
};
