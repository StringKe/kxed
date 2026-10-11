//! `livecell.uploads.*`：上传在共享对象存储里的 key 前缀、单次请求上限与 token 签名密钥。连接参数归
//! `object_store.s3.*`；`LivecellPlugin::object_store_uploads` 打开后前缀非法或密钥缺失让预检与 build 同样失败。

use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use kxed_core::{ConfigError, ConfigSection, ExposeSecret, SecretString};
use kxed_livecell::UploadTokenKey;
use serde::Deserialize;
use serde_json::{json, Value};
use std::time::Duration;

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ObjectStoreUploadSettings {
    /// 对象 key 的前缀段，上传落在 `<prefix>/<page>/<uuid>-<name>`。
    pub prefix: String,
    /// 单次存储请求的上限，超时按存储暂不可用回 503。
    #[serde(with = "humantime_serde")]
    pub timeout: Duration,
    /// 签发上传 token 的 secret，base64 解码后至少 32 字节；全集群与重启前后必须相同。
    pub token_key_base64: SecretString,
}

kxed_core::config_section!(
    ObjectStoreUploadSettings,
    plugins = [crate::LivecellPlugin],
    cluster_consistent = ["prefix", "token_key_base64"],
    secret_keys = ["token_key_base64"]
);

impl ConfigSection for ObjectStoreUploadSettings {
    const NAMESPACE: &'static str = "livecell.uploads";

    fn defaults() -> Value {
        json!({
            "prefix": "uploads",
            "timeout": "10s"
        })
    }

    fn validate(&self) -> Result<(), ConfigError> {
        if super::prefix_path(&self.prefix).is_err() {
            return Err(ConfigError::Section {
                namespace: Self::NAMESPACE,
                message: "prefix must be a non-empty object path without `.` or `..` segments"
                    .to_string(),
            });
        }
        self.token_key()?;
        ConfigError::ensure_duration_range(
            Self::NAMESPACE,
            "timeout",
            self.timeout,
            Duration::from_secs(1),
            Duration::from_secs(300),
        )
    }
}

impl ObjectStoreUploadSettings {
    /// 预检与 start 共用：密钥不合格时两处给出同一条不含密钥内容的错误。
    pub fn token_key(&self) -> Result<UploadTokenKey, ConfigError> {
        STANDARD
            .decode(self.token_key_base64.expose_secret())
            .ok()
            .and_then(|secret| UploadTokenKey::from_secret(&secret))
            .ok_or_else(|| ConfigError::Section {
                namespace: Self::NAMESPACE,
                message: "token_key_base64 must be valid base64 for at least 32 bytes".to_string(),
            })
    }
}
