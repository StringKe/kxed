use kxed_core::{ConfigError, ConfigSection};
use serde::Deserialize;

/// `[mesh.iam]` 配置子节：声明本应用对外可访问的后台入口 `admin_url`，消除代码中硬编码地址。
#[derive(Clone, Debug, Default, Deserialize, PartialEq, Eq)]
#[non_exhaustive]
pub struct MeshIamConfig {
    /// 本应用对外暴露的 Fly 后台入口 URL（如 `https://billing.example.com/admin`），配置后在启动时覆盖 `AppManifest::admin_url`。
    #[serde(default)]
    pub admin_url: Option<String>,
}

impl MeshIamConfig {
    pub(crate) fn validate(&self) -> Result<(), ConfigError> {
        if let Some(url) = &self.admin_url {
            let trimmed = url.trim();
            if trimmed.is_empty()
                || !(trimmed.starts_with("https://")
                    || trimmed.starts_with("http://")
                    || trimmed.starts_with('/'))
                || trimmed.bytes().any(|b| b.is_ascii_control() || b == b' ')
            {
                return Err(ConfigError::section(
                    super::config::MeshConfig::NAMESPACE,
                    "iam.admin_url must be a valid http://, https:// or local / URL",
                ));
            }
        }
        Ok(())
    }
}
