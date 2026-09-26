//! 服务端认证记录让登出与撤销在 HTTP 和长连接之间保持一致。

mod config;
mod jwt;
mod layer;
mod password;
mod plugin;
mod stateful;

pub use config::{AuthConfig, AuthPolicy, PasswordConfig};
pub use jwt::{IdentityClaimConfig, JwtAlgorithm, JwtConfig, JwtKeyConfig, JwtKeyMaterial};
pub use password::{PasswordVerifier, PasswordVerifyError};
pub use plugin::{AuthCapability, AuthPlugin};
#[cfg(feature = "storage-sql")]
pub use stateful::SqlAuthStore;
pub use stateful::{
    AuthError, AuthFuture, AuthKind, AuthPrincipal, AuthSessionInfo, AuthSessionValidator,
    AuthSessions, AuthStore, IssuedToken, LoginOptions, LoginPolicy, MemoryAuthStore, RevokeScope,
    StatefulAuthConfig, StoredAuthSession,
};

pub use argon2;
pub use jsonwebtoken;
#[cfg(feature = "storage-sql")]
pub use sea_orm;

/// Auth 签发与验证的身份所属的 guard。
pub const AUTH_GUARD: &str = "user";

pub(crate) fn auth_guard() -> kxed_core::GuardName {
    kxed_core::GuardName::new(AUTH_GUARD).expect("AUTH_GUARD is a valid guard name")
}

#[cfg(test)]
mod tests;
