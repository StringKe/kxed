//! OAuth2 / OIDC 授权码流（PKCE S256、防重放 `state` / `nonce`）、OIDC Discovery + `ArcSwap` JWKS 缓存验签、Telegram Login Widget 验签以及防接管与防自锁外部身份绑定存储。

mod apple;
mod apple_p256;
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
    generate_apple_client_secret, generate_apple_client_secret_at, parse_apple_form_post_user,
    AppleClientSecretConfig, AppleFormPostUser, AppleUserName, APPLE_ISSUER,
    DEFAULT_APPLE_CLIENT_SECRET_LIFETIME, MAX_APPLE_CLIENT_SECRET_LIFETIME,
};
pub use client::OAuthClient;
pub use config::{
    OAuthClientConfig, OAuthProviderConfig, DEFAULT_CLOCK_SKEW, DEFAULT_DISCOVERY_TTL,
    DEFAULT_JWKS_MIN_REFRESH_INTERVAL, DEFAULT_JWKS_TTL, DEFAULT_STATE_LIFETIME,
};
pub use error::OAuthError;
pub use jwks::JwksCache;
pub use linking::{can_auto_link_by_email, resolve_email_match, OAuthEmailMatch};
pub use model::{
    OAuthAuthorizationOptions, OAuthAuthorizationStart, OAuthIdentityLink, OAuthIdentityProfile,
    OAuthPendingState, OAuthTokenResponse, OAuthUserInfo, OidcClaims, OidcDiscoveryDocument,
};
pub use pkce::pkce_s256_challenge;
pub use state_store::{
    CacheOAuthStateStore, OAuthStateStore, OAuthStoredState, DEFAULT_OAUTH_STATE_KEY_PREFIX,
    DEFAULT_OAUTH_USED_TTL,
};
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
#[cfg(any(feature = "auth-sql", all(feature = "auth-oauth", feature = "seaorm")))]
#[cfg_attr(
    docsrs,
    doc(cfg(any(feature = "auth-sql", all(feature = "auth-oauth", feature = "seaorm"))))
)]
pub use store::SqlOAuthIdentityStore;
pub use store::{
    MemoryOAuthIdentityStore, OAuthIdentityStore, OAuthTables, OAUTH_IDENTITIES_TABLE,
};
pub use telegram::{
    verify_telegram_login, verify_telegram_mini_app_data, verify_telegram_mini_app_init_data,
    TelegramLoginPayload, TelegramMiniAppData, TelegramMiniAppUser, TELEGRAM_MAX_FUTURE_SKEW,
};

#[cfg(test)]
mod tests;
