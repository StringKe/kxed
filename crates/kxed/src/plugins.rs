//! 由 `kxed` facade 重新导出的官方集成。

#[cfg(feature = "auth")]
pub mod auth {
    pub use kxed_plugin_auth::*;
}

#[cfg(feature = "authz")]
pub mod authz {
    pub use kxed_plugin_authz::*;
}

#[cfg(feature = "cache")]
pub mod cache {
    pub use kxed_plugin_cache::*;
}

#[cfg(feature = "livecell")]
pub mod livecell {
    pub use kxed_plugin_livecell::*;

    #[cfg(feature = "livecell-fly")]
    pub use kxed_livecell_fly as fly;
}

#[cfg(feature = "redis")]
pub mod redis {
    pub use kxed_plugin_redis::*;
}

#[cfg(feature = "search")]
pub mod search {
    pub use kxed_plugin_search::*;
}

#[cfg(feature = "security")]
pub mod security {
    pub use kxed_plugin_security::*;
}

#[cfg(any(
    feature = "session-memory",
    feature = "session-redis",
    feature = "auth-session"
))]
pub mod session {
    pub use kxed_plugin_session::*;
}

#[cfg(any(
    feature = "seaorm-postgres",
    feature = "seaorm-mysql",
    feature = "seaorm-sqlite"
))]
pub mod seaorm {
    pub use kxed_plugin_seaorm::*;
}
