use kxed_core::{is_path_rule, ConfigError, ConfigSection, SecretString};
use serde::Deserialize;
use serde_json::{json, Value};
use std::path::PathBuf;

/// 默认 NSH 服务端路由前缀。
pub const DEFAULT_NSH_PREFIX: &str = "/_nsh";

/// 默认更新渠道名。
pub const DEFAULT_NSH_CHANNEL: &str = "stable";

/// Native Shell Web 静态托管与本地开发代理配置。
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct NshWebConfig {
    /// 挂载路径前缀（如 `"/app"` 或 `"/"`）。
    pub mount_path: String,
    /// `nsh package --target web` 输出目录路径。
    pub dist_dir: Option<PathBuf>,
    /// 本地开发 `nsh dev` 代理上游地址（如 `"http://127.0.0.1:5173"`）。
    pub dev_proxy_url: Option<String>,
}

impl NshWebConfig {
    /// 从静态产物目录构造 Web 托管配置。
    pub fn static_dir(mount_path: impl Into<String>, dist_dir: impl Into<PathBuf>) -> Self {
        Self {
            mount_path: mount_path.into(),
            dist_dir: Some(dist_dir.into()),
            dev_proxy_url: None,
        }
    }

    /// 从本地 `nsh dev` 地址构造开发代理配置。
    pub fn dev_proxy(mount_path: impl Into<String>, upstream_url: impl Into<String>) -> Self {
        Self {
            mount_path: mount_path.into(),
            dist_dir: None,
            dev_proxy_url: Some(upstream_url.into()),
        }
    }

    pub(crate) fn validate(&self) -> Result<(), String> {
        if !is_path_rule(&self.mount_path) {
            return Err(format!(
                "nsh.web mount_path {:?} must be a valid path rule (e.g. '/app' or '/')",
                self.mount_path
            ));
        }
        if self.dist_dir.is_none() && self.dev_proxy_url.is_none() {
            return Err("nsh.web requires either dist_dir or dev_proxy_url".to_owned());
        }
        if let Some(url) = &self.dev_proxy_url {
            if !(url.starts_with("http://") || url.starts_with("https://")) {
                return Err(format!(
                    "nsh.web dev_proxy_url {:?} must start with http:// or https://",
                    url
                ));
            }
        }
        Ok(())
    }
}

/// `[nsh]` 插件配置段。
#[derive(Clone, Deserialize)]
#[non_exhaustive]
pub struct NshConfig {
    /// NSH 更新与吊销列表 HTTP 路由前缀，默认 `"/_nsh"`。
    #[serde(default = "default_prefix")]
    pub prefix: String,
    /// 可选的 Ed25519 更新清单签名私钥（Base64 编码的 32 字节种子或 PKCS#8 DER），用于自动生成 `latest.json.sig`。
    #[serde(default)]
    pub signing_key_base64: Option<SecretString>,
    /// 可选的 NSH Web 挂载路径（例如 `"/app"` 或 `"/"`）。
    #[serde(default)]
    pub web_mount_path: Option<String>,
    /// 可选的 `nsh package --target web` 静态产物目录。
    #[serde(default)]
    pub web_dist_dir: Option<String>,
    /// 可选的本地 `nsh dev` 反向代理上游地址。
    #[serde(default)]
    pub web_dev_proxy_url: Option<String>,
}

fn default_prefix() -> String {
    DEFAULT_NSH_PREFIX.to_owned()
}

impl Default for NshConfig {
    fn default() -> Self {
        Self {
            prefix: default_prefix(),
            signing_key_base64: None,
            web_mount_path: None,
            web_dist_dir: None,
            web_dev_proxy_url: None,
        }
    }
}

impl std::fmt::Debug for NshConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("NshConfig")
            .field("prefix", &self.prefix)
            .field(
                "signing_key_base64",
                &self.signing_key_base64.as_ref().map(|_| "[REDACTED]"),
            )
            .field("web_mount_path", &self.web_mount_path)
            .field("web_dist_dir", &self.web_dist_dir)
            .field("web_dev_proxy_url", &self.web_dev_proxy_url)
            .finish()
    }
}

impl NshConfig {
    pub(crate) fn web_config(&self) -> Option<NshWebConfig> {
        let mount_path = self.web_mount_path.as_ref()?;
        if self.web_dist_dir.is_none() && self.web_dev_proxy_url.is_none() {
            return None;
        }
        Some(NshWebConfig {
            mount_path: mount_path.clone(),
            dist_dir: self.web_dist_dir.as_ref().map(PathBuf::from),
            dev_proxy_url: self.web_dev_proxy_url.clone(),
        })
    }
}

kxed_core::config_section!(NshConfig, owners = [crate::nsh::NshPlugin]);

impl ConfigSection for NshConfig {
    const NAMESPACE: &'static str = "nsh";

    fn defaults() -> Value {
        json!({
            "prefix": DEFAULT_NSH_PREFIX
        })
    }

    fn validate(&self) -> Result<(), ConfigError> {
        if !is_path_rule(&self.prefix) {
            return Err(ConfigError::Section {
                namespace: Self::NAMESPACE,
                message: format!(
                    "nsh.prefix {:?} must be a valid path rule (e.g. '/_nsh')",
                    self.prefix
                ),
            });
        }
        if let Some(web) = self.web_config() {
            web.validate().map_err(|message| ConfigError::Section {
                namespace: Self::NAMESPACE,
                message,
            })?;
        }
        Ok(())
    }
}
