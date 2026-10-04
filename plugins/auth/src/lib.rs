//! 服务端认证记录让登出与撤销在 HTTP 和长连接之间保持一致。

#![cfg_attr(docsrs, feature(doc_cfg))]

mod cleanup;
mod config;
#[cfg(feature = "fuzz")]
#[doc(hidden)]
pub mod fuzz_entry;
mod guards;
mod jwt;
mod layer;
mod metrics;
mod password;
mod plugin;
mod scope;
mod stateful;

pub use config::{AuthConfig, AuthGuardConfig, AuthPolicy, GuardPathConfig, PasswordConfig};
pub use guards::{AuthGuard, AuthGuards};
pub use jwt::crypto::{install_crypto_provider, jsonwebtoken, RING_PROVIDER};
pub use jwt::{IdentityClaimConfig, JwtAlgorithm, JwtConfig, JwtKeyConfig, JwtKeyMaterial};
pub use metrics::{AuthMetrics, AuthOutcome};
pub use password::{PasswordVerifier, PasswordVerifyError};
pub use plugin::{AuthCapability, AuthPlugin};
pub use scope::TokenScope;
#[cfg(feature = "storage-sql")]
#[cfg_attr(docsrs, doc(cfg(feature = "storage-sql")))]
pub use stateful::SqlAuthStore;
pub use stateful::{
    AuthAudit, AuthError, AuthFuture, AuthKind, AuthPrincipal, AuthSessionInfo,
    AuthSessionValidator, AuthSessions, AuthStore, IssuedToken, LoginOptions, LoginPolicy,
    MemoryAuthStore, RevokeScope, StatefulAuthConfig, StoredAuthSession, UnavailableCause,
};

pub use argon2;
#[cfg(feature = "storage-sql")]
#[cfg_attr(docsrs, doc(cfg(feature = "storage-sql")))]
pub use sea_orm;

#[cfg(test)]
mod tests;
