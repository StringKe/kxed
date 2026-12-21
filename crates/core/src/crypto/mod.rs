//! 应用级加解密、签名 URL、签名 token、签名或加密的 cookie 与 webhook 验签，共用配置 `app.key` 与 `app.previous_keys`。
//! 格式、密钥派生与轮换见同目录 `README.md`。

mod blind_index;
mod cipher;
mod config;
mod cookies;
#[cfg(feature = "fuzz")]
#[doc(hidden)]
pub mod fuzz_entry;
mod key;
mod layer;
mod scoped_cookies;
mod secret;
mod signer;
mod slug;
mod url;
mod webhook;

#[cfg(test)]
mod blind_index_tests;
#[cfg(test)]
mod cipher_tests;
#[cfg(test)]
mod config_tests;
#[cfg(test)]
mod key_tests;
#[cfg(test)]
mod layer_tests;
#[cfg(test)]
mod secret_tests;
#[cfg(test)]
mod signer_tests;
#[cfg(test)]
mod slug_tests;
#[cfg(test)]
mod tests;

pub use blind_index::{
    BlindIndexKeyError, BlindIndexKeyRing, BLIND_INDEX_HEX_LEN, BLIND_INDEX_KEY_BYTES,
    MIN_BLIND_INDEX_KEY_BYTES,
};
pub use cipher::{Crypto, CryptoError};
pub use config::AppConfig;
pub use cookies::{Cookie, CookieFuture, CookieLayer, CookieService, Cookies, SameSite};
pub use key::{is_weak_key_bytes, AppKey, AppKeyError, AppKeyRing, MIN_APP_KEY_BYTES};
pub use layer::{require_signature, RequireSignature, RequireSignatureLayer};
pub use scoped_cookies::ScopedCookies;
pub use secret::{
    decrypt_secret, decrypt_secret_with_aad, encrypt_secret, encrypt_secret_with_aad,
    is_encrypted_secret, mask_secret, SECRET_CIPHERTEXT_PREFIX,
};
pub use signer::{SignatureError, Signer};
pub use slug::{
    format_cookie_name, format_prefixed_name, is_valid_app_slug, slugify_app_name,
    MAX_APP_NAME_BYTES, MAX_APP_SLUG_BYTES,
};
pub use webhook::{
    VerifiedWebhook, Webhook, WebhookConfigError, WebhookScheme, WebhookSecretError, WebhookSource,
    WebhookSources, WebhooksConfig, UNTIMED_REPLAY_RETENTION, WEBHOOK_TOLERANCE,
};

pub use crate::ctx::AppCtxCrypto;

use crate::{AppCtx, AppErr};
use std::sync::Arc;

#[track_caller]
pub(crate) fn keyring_of(ctx: &AppCtx) -> Result<AppKeyRing, AppErr> {
    if let Some(keyring) = ctx.state::<AppKeyRing>() {
        return Ok((*keyring).clone());
    }
    let config = app_config(ctx)?;
    config.keyring().ok_or_else(key_missing)
}

#[track_caller]
pub(crate) fn crypto_of(ctx: &AppCtx) -> Result<Crypto, AppErr> {
    Ok(Crypto::from_keyring(keyring_of(ctx)?))
}

#[track_caller]
pub(crate) fn signer_of(ctx: &AppCtx) -> Result<Signer, AppErr> {
    let keys = keyring_of(ctx)?;
    let url = app_config(ctx).ok();
    Ok(Signer::from_keyring(
        keys,
        url.as_deref().and_then(AppConfig::url),
    ))
}

pub(crate) fn webhook_of<S: WebhookSource>(ctx: &AppCtx) -> Result<Webhook, AppErr> {
    webhook::resolve::<S>(ctx)
}

#[track_caller]
fn app_config(ctx: &AppCtx) -> Result<Arc<AppConfig>, AppErr> {
    match ctx.config::<AppConfig>() {
        Ok(config) => Ok(config),
        Err(error) => Err(AppErr::internal(error)),
    }
}

#[track_caller]
fn key_missing() -> AppErr {
    AppErr::wiring(
        "app.key is not configured; set KXED__APP__KEY to the output of `<app> setup --keygen` or `openssl rand 64 | base64 | tr -d '\\n'`",
    )
    .with_code("app_key_missing")
}
