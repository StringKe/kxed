//! 服务端认证记录让登出与撤销在 HTTP 和长连接之间保持一致。

#![cfg_attr(docsrs, feature(doc_cfg))]

#[cfg(any(feature = "storage-postgres", feature = "storage-mysql"))]
const _: () = sqlx_core::REQUIRES_KXED_PATCH_CRATES_IO_IN_ROOT_CARGO_TOML; // 上游 sqlx-core 没有这个常量：漏配 [patch.crates-io] 时在这里编译失败。

#[cfg(feature = "storage-sql")]
mod accounts;
mod anonymous;
mod cleanup;
mod commands;
mod config;
mod ctx;
#[cfg(feature = "fuzz")]
#[doc(hidden)]
pub mod fuzz_entry;
mod guards;
#[cfg(feature = "session")]
mod intended;
mod jwt;
mod layer;
mod login_page;
mod metrics;
mod password;
mod password_upgrade;
mod plugin;
mod recent_auth;
mod saturation;
mod scope;
mod stateful;
mod topology;
mod totp;
mod totp_setup;
mod two_factor;

#[cfg(feature = "storage-sql")]
#[cfg_attr(docsrs, doc(cfg(feature = "storage-sql")))]
pub use accounts::{
    user_recovery_codes, users, AccountLogin, SeaOrmAccounts, TotpRekey, ACCOUNT_LOGIN_QUOTA,
    LOGIN_QUOTA, MIN_PASSWORD_CHARS, SOURCE_QUOTA,
};
pub use anonymous::{AnonymousPaths, AnonymousRule};
pub use config::{AuthConfig, AuthGuardConfig, AuthPolicy, GuardPathConfig, PasswordConfig};
pub use ctx::AppCtxAuth;
pub use guards::{AuthGuard, AuthGuards};
#[cfg(feature = "session")]
#[cfg_attr(docsrs, doc(cfg(feature = "session")))]
pub use intended::{remember_intended, take_intended, INTENDED_SESSION_KEY};
pub use jwt::crypto::{install_crypto_provider, jsonwebtoken, RING_PROVIDER};
pub use jwt::{IdentityClaimConfig, JwtAlgorithm, JwtConfig, JwtKeyConfig, JwtKeyMaterial};
pub use login_page::login_url;
pub use metrics::{AuthMetrics, AuthOutcome};
pub use password::{PasswordVerifier, PasswordVerifyError};
pub use password_upgrade::PasswordCheck;
pub use plugin::{AuthCapability, AuthPlugin, DeclaredGuards};
pub use recent_auth::{
    require_recent_auth, RecentAuth, RequireRecentAuth, RequireRecentAuthService,
    PASSWORD_CONFIRMATION_QUOTA, RECENT_AUTH_HEADER, RECENT_AUTH_LIFETIME, RECENT_AUTH_SESSION_KEY,
};
pub use scope::TokenScope;
#[cfg(feature = "storage-sql")]
#[cfg_attr(docsrs, doc(cfg(feature = "storage-sql")))]
pub use stateful::SqlAuthStore;
pub use stateful::{
    AuthAudit, AuthError, AuthKind, AuthPrincipal, AuthSessionInfo, AuthSessionValidator,
    AuthSessions, AuthStore, IssuedToken, LoginOptions, LoginPolicy, MemoryAuthStore, RevokeScope,
    SharedAuthStore, StatefulAuthConfig, StoredAuthSession, UnavailableCause,
};
pub use totp::{
    hash_recovery_code, recovery_codes, verify_recovery_code, TotpError, TotpSecret,
    TOTP_STEP_SECONDS,
};
pub use totp_setup::{
    TotpAccounts, TotpEnrollment, TotpSetup, RECOVERY_CODE_COUNT, TOTP_SETUP_LIFETIME,
};
pub use two_factor::{
    PendingLogin, StoredTotp, TwoFactorAccounts, TwoFactorLogin, LOGIN_CHALLENGE_LIFETIME,
    TWO_FACTOR_QUOTA,
};

pub use argon2;
#[cfg(feature = "storage-sql")]
#[cfg_attr(docsrs, doc(cfg(feature = "storage-sql")))]
pub use sea_orm;

#[cfg(test)]
mod tests;

#[cfg(doctest)]
#[doc = include_str!("../README.md")]
mod readme_examples {}
