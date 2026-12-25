//! OAuth2 / OIDC 授权码流（PKCE S256、防重放 `state` / `nonce`）、OIDC Discovery + `ArcSwap` JWKS 缓存验签、Telegram Login Widget 验签以及防接管与防自锁外部身份绑定存储。

mod apple;
mod client;
mod config;
mod error;
mod jwks;
mod linking;
mod model;
mod oidc;
mod pkce;
mod presets;
mod redirect;
mod state_store;
mod store;
mod telegram;
mod token;
mod userinfo;

pub use apple::{
    APPLE_ISSUER, AppleClientSecretConfig, AppleFormPostUser, AppleUserName,
    DEFAULT_APPLE_CLIENT_SECRET_LIFETIME, MAX_APPLE_CLIENT_SECRET_LIFETIME,
    generate_apple_client_secret, generate_apple_client_secret_at, parse_apple_form_post_user,
};
pub use client::OAuthClient;
pub use config::{
    DEFAULT_CLOCK_SKEW, DEFAULT_DISCOVERY_TTL, DEFAULT_JWKS_MIN_REFRESH_INTERVAL, DEFAULT_JWKS_TTL,
    DEFAULT_STATE_LIFETIME, OAuthClientConfig, OAuthProviderConfig,
};
pub use error::OAuthError;
pub use jwks::JwksCache;
pub use linking::{OAuthEmailMatch, can_auto_link_by_email, resolve_email_match};
pub use model::{
    OAuthAuthorizationOptions, OAuthAuthorizationStart, OAuthIdentityLink, OAuthIdentityProfile,
    OAuthPendingState, OAuthTokenResponse, OAuthUserInfo, OidcClaims, OidcDiscoveryDocument,
};
pub use pkce::pkce_s256_challenge;
pub use state_store::{
    CacheOAuthStateStore, DEFAULT_OAUTH_STATE_KEY_PREFIX, DEFAULT_OAUTH_USED_TTL, OAuthStateStore,
    OAuthStoredState,
};
#[cfg(any(feature = "auth-sql", all(feature = "auth-oauth", feature = "seaorm")))]
#[cfg_attr(
    docsrs,
    doc(cfg(any(feature = "auth-sql", all(feature = "auth-oauth", feature = "seaorm"))))
)]
pub use store::SqlOAuthIdentityStore;
#[cfg(all(
    any(feature = "auth-sql", all(feature = "auth-oauth", feature = "seaorm")),
    feature = "seaorm-migration"
))]
#[cfg_attr(
    docsrs,
    doc(cfg(all(
        any(feature = "auth-sql", all(feature = "auth-oauth", feature = "seaorm")),
        feature = "seaorm-migration"
    )))
)]
pub use store::oauth_migrations;
#[cfg(all(
    any(feature = "auth-sql", all(feature = "auth-oauth", feature = "seaorm")),
    feature = "seaorm-migration"
))]
#[cfg_attr(
    docsrs,
    doc(cfg(all(
        any(feature = "auth-sql", all(feature = "auth-oauth", feature = "seaorm")),
        feature = "seaorm-migration"
    )))
)]
#[allow(unused_imports)]
pub use store::oauth_migrations_with_tables;
pub use store::{
    MemoryOAuthIdentityStore, OAUTH_IDENTITIES_TABLE, OAuthIdentityStore, OAuthTables,
};
pub use telegram::{
    TELEGRAM_MAX_FUTURE_SKEW, TelegramLoginPayload, TelegramMiniAppData, TelegramMiniAppUser,
    verify_telegram_login, verify_telegram_mini_app_data, verify_telegram_mini_app_init_data,
};

#[cfg(test)]
mod tests;
