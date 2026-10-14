//! 应用级加解密、签名 URL、签名 token、签名或加密的 cookie 与 webhook 验签，共用配置 `app.key` 与 `app.previous_keys`。
//! 格式、密钥派生与轮换见同目录 `README.md`。

mod cipher;
mod config;
mod cookies;
#[cfg(feature = "fuzz")]
#[doc(hidden)]
pub mod fuzz_entry;
mod key;
mod layer;
mod signer;
mod url;
mod webhook;

#[cfg(test)]
mod cipher_tests;
#[cfg(test)]
mod config_tests;
#[cfg(test)]
mod cookie_tests;
#[cfg(test)]
mod layer_tests;
#[cfg(test)]
mod signer_tests;

pub use cipher::{Crypto, CryptoError};
pub use config::AppConfig;
pub use cookies::{Cookie, CookieFuture, CookieLayer, CookieService, Cookies, SameSite};
pub use key::{AppKey, AppKeyError, MIN_APP_KEY_BYTES};
pub use layer::{require_signature, RequireSignature, RequireSignatureLayer};
pub use signer::{SignatureError, Signer};
pub use webhook::{
    InvalidWebhookSecret, VerifiedWebhook, Webhook, WebhookConfigError, WebhookScheme,
    WebhookSource, WebhookSources, WebhooksConfig, UNTIMED_REPLAY_RETENTION, WEBHOOK_TOLERANCE,
};

use crate::{AppCtx, AppErr};
use std::sync::Arc;

/// 任何上下文都能取 [`Crypto`] 与 [`Signer`]；facade prelude 匿名引入。
/// `app.key` 未配置时返回 500、code `app_key_missing`，不退化成明文或不签名。
pub trait AppCtxCrypto {
    fn crypto(&self) -> Result<Crypto, AppErr>;

    fn signer(&self) -> Result<Signer, AppErr>;

    /// 来源 `S` 的验签与签名句柄，签名格式取 `S::SCHEME`，密钥按配置 `webhooks.<S::NAME>`。
    fn webhook<S: WebhookSource>(&self) -> Result<Webhook, AppErr>;
}

impl<C> AppCtxCrypto for C
where
    C: AsRef<AppCtx> + ?Sized,
{
    fn crypto(&self) -> Result<Crypto, AppErr> {
        let config = app_config(self.as_ref())?;
        config
            .keyring()
            .map(Crypto::from_keyring)
            .ok_or_else(key_missing)
    }

    fn signer(&self) -> Result<Signer, AppErr> {
        let config = app_config(self.as_ref())?;
        let keys = config.keyring().ok_or_else(key_missing)?;
        Ok(Signer::from_keyring(keys, config.url()))
    }

    fn webhook<S: WebhookSource>(&self) -> Result<Webhook, AppErr> {
        webhook::resolve::<S>(self.as_ref())
    }
}

fn app_config(ctx: &AppCtx) -> Result<Arc<AppConfig>, AppErr> {
    ctx.config::<AppConfig>().map_err(AppErr::internal)
}

fn key_missing() -> AppErr {
    AppErr::internal(
        "app.key is not configured; set KXED__APP__KEY to the output of `openssl rand 64 | base64 | tr -d '\\n'`",
    )
    .with_code("app_key_missing")
}
