//! `livecell.uploads.*`：上传在共享对象存储里的 key 前缀、单次请求上限、直传字节上限与 token 签名密钥；连接参数归 `object_store.s3.*`，`LivecellPlugin::with_object_store_uploads` 开启后前缀非法或密钥缺失会让预检与 build 失败。

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use kxed_core::crypto::AppConfig;
use kxed_core::{ConfigError, ConfigSection, ExposeSecret, SecretString};
use kxed_livecell::UploadTokenKey;
use serde::Deserialize;
use serde_json::{Value, json};
use std::time::Duration;

/// `AppKey::derive` 的用途名；改动它等于换掉签发全部已存上传 token 的密钥。
const DERIVED_PURPOSE: &str = "livecell upload token";

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
#[non_exhaustive]
pub struct ObjectStoreUploadConfig {
    /// 对象 key 的前缀段，上传落在 `<prefix>/<page>/<snowflake-id>-<name>`。
    pub prefix: String,
    /// 单次存储请求的上限，超时按存储暂不可用回 503。
    #[serde(with = "kxed_duration")]
    pub timeout: Duration,
    /// `FileUpload::direct()` 单个文件的字节上限，签进直传 URL 的 `Content-Length`。
    pub direct_max_bytes: u64,
    /// 签发上传 token 的 secret，按 `app.key` 的写法解码后至少 32 字节；未配置时从 `app.key` 派生并随 `app.previous_keys` 轮换，配置后只用它签发，轮换前使用的值写入 `previous_token_keys`。
    pub token_key: Option<SecretString>,
    /// 仅用于校验轮换前签发的 token 的 `token_key` 列表。
    #[serde(default)]
    pub previous_token_keys: Vec<SecretString>,
}

kxed_core::config_section!(
    ObjectStoreUploadConfig,
    owners = [crate::livecell::LivecellPlugin],
    cluster_consistent = [
        "prefix",
        "direct_max_bytes",
        "token_key",
        "previous_token_keys"
    ],
    secret_keys = ["token_key", "previous_token_keys"]
);

impl ConfigSection for ObjectStoreUploadConfig {
    const NAMESPACE: &'static str = "livecell.uploads";

    fn defaults() -> Value {
        json!({
            "prefix": "uploads",
            "timeout": "10s",
            "direct_max_bytes": super::DIRECT_MAX_BYTES,
            "previous_token_keys": []
        })
    }

    fn validate(&self) -> Result<(), ConfigError> {
        if super::prefix_path(&self.prefix).is_err() {
            return Err(invalid(
                "prefix must be a non-empty object path without `.` or `..` segments",
            ));
        }
        for secret in self.token_key.iter().chain(&self.previous_token_keys) {
            explicit_key(secret)?;
        }
        if !(1..=super::DIRECT_MAX_BYTES_LIMIT).contains(&self.direct_max_bytes) {
            return Err(invalid(
                "direct_max_bytes must be between 1 and 5368709120 (the S3 single PUT limit)",
            ));
        }
        if self.token_key.is_none() && !self.previous_token_keys.is_empty() {
            return Err(invalid(
                "previous_token_keys requires token_key; keys derived from app.key rotate with app.previous_keys",
            ));
        }
        ConfigError::ensure_duration_range(
            Self::NAMESPACE,
            "timeout",
            self.timeout,
            Duration::from_secs(1),
            Duration::from_secs(300),
        )
    }
}

impl ObjectStoreUploadConfig {
    /// 预检与 start 共用：显式 `token_key` 优先，否则从 `app.key` 派生；第一把签发，轮换前的只校验。
    /// 两者都没有时两处给出同一条不含密钥内容的错误。
    pub fn signing_key(&self, app: &AppConfig) -> Result<UploadTokenKey, ConfigError> {
        let keys: Vec<UploadTokenKey> = match &self.token_key {
            Some(explicit) => std::iter::once(explicit)
                .chain(&self.previous_token_keys)
                .map(explicit_key)
                .collect::<Result<_, _>>()?,
            None => app
                .keys()
                .filter_map(|key| {
                    let mut secret = [0u8; 32];
                    key.derive(DERIVED_PURPOSE, &mut secret);
                    UploadTokenKey::from_secret(&secret)
                })
                .collect(),
        };
        let mut keys = keys.into_iter();
        let current = keys.next().ok_or_else(|| invalid("LivecellPlugin::with_object_store_uploads needs a key to sign upload tokens: set app.key (KXED__APP__KEY, the token key is derived from it) or livecell.uploads.token_key (KXED__LIVECELL__UPLOADS__TOKEN_KEY)"))?;
        Ok(keys.fold(current, |key, previous| key.with_previous(&previous)))
    }
}

/// 与 `AppKey::from_base64` 同一写法：标准 base64，可带 `base64:` 前缀，空白忽略。
fn explicit_key(secret: &SecretString) -> Result<UploadTokenKey, ConfigError> {
    let text = secret.expose_secret().trim();
    let text = text.strip_prefix("base64:").unwrap_or(text);
    let compact: String = text.split_ascii_whitespace().collect();
    STANDARD
        .decode(compact)
        .ok()
        .and_then(|secret| UploadTokenKey::from_secret(&secret))
        .ok_or_else(|| invalid("token_key and previous_token_keys must be standard base64 (optionally prefixed with base64:) for at least 32 bytes"))
}

fn invalid(message: &str) -> ConfigError {
    ConfigError::Section {
        namespace: ObjectStoreUploadConfig::NAMESPACE,
        message: message.to_string(),
    }
}
