use kxed_core::{ConfigError, ConfigSection, SecretString, is_path_rule};
use serde::Deserialize;
use serde_json::{Value, json};

/// 默认通用交付与吊销控制面路由前缀。
pub const DEFAULT_DELIVERY_PREFIX: &str = "/_delivery";

/// 默认更新渠道名。
pub const DEFAULT_DELIVERY_CHANNEL: &str = "stable";

/// `[delivery]` 插件配置段。
#[derive(Clone, Deserialize)]
#[non_exhaustive]
pub struct DeliveryConfig {
    /// 更新与吊销列表 HTTP 路由前缀，默认 `"/_delivery"`。
    #[serde(default = "default_prefix")]
    pub prefix: String,
    /// 可选的 Ed25519 更新清单签名私钥（Base64 编码的 32 字节种子或 PKCS#8 DER），用于自动生成 `latest.json.sig`。
    #[serde(default)]
    pub signing_key_base64: Option<SecretString>,
    /// 可选对外公共基础 URL（用于将 Tauri Updater 投影中的相对资产路径解析为绝对 URL）。
    #[serde(default)]
    pub public_base_url: Option<String>,
}

fn default_prefix() -> String {
    DEFAULT_DELIVERY_PREFIX.to_owned()
}

impl Default for DeliveryConfig {
    fn default() -> Self {
        Self {
            prefix: default_prefix(),
            signing_key_base64: None,
            public_base_url: None,
        }
    }
}

impl std::fmt::Debug for DeliveryConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DeliveryConfig")
            .field("prefix", &self.prefix)
            .field(
                "signing_key_base64",
                &self.signing_key_base64.as_ref().map(|_| "[REDACTED]"),
            )
            .field("public_base_url", &self.public_base_url)
            .finish()
    }
}

kxed_core::config_section!(DeliveryConfig, owners = [crate::delivery::DeliveryPlugin]);

impl ConfigSection for DeliveryConfig {
    const NAMESPACE: &'static str = "delivery";

    fn defaults() -> Value {
        json!({
            "prefix": DEFAULT_DELIVERY_PREFIX
        })
    }

    fn validate(&self) -> Result<(), ConfigError> {
        if !is_path_rule(&self.prefix) {
            return Err(ConfigError::Section {
                namespace: Self::NAMESPACE,
                message: format!(
                    "delivery.prefix {:?} must be a valid path rule (e.g. '/_delivery')",
                    self.prefix
                ),
            });
        }
        if let Some(base) = &self.public_base_url {
            if !(base.starts_with("http://") || base.starts_with("https://")) {
                return Err(ConfigError::Section {
                    namespace: Self::NAMESPACE,
                    message: format!(
                        "delivery.public_base_url {:?} must start with http:// or https://",
                        base
                    ),
                });
            }
        }
        Ok(())
    }
}
