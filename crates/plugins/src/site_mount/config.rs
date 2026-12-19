use crate::site_mount::host::normalize_binding_host;
use crate::site_mount::SiteMountError;
use kxed_core::{config_section, ConfigError, ConfigSection};
use serde::Deserialize;
use serde_json::{json, Value};
use std::path::PathBuf;

const DEFAULT_CACHE_DIR: &str = "storage/site-cache";

/// `site_mount.*`：本机产物缓存目录与未登记主机名使用的兜底主机。
#[derive(Clone, Debug, Deserialize)]
#[serde(default, deny_unknown_fields)]
#[non_exhaustive]
pub struct SiteMountConfig {
    /// 从对象存储拉取并校验后的产物缓存目录（默认 `storage/site-cache`）。
    pub cache_dir: PathBuf,
    /// 未登记主机名转发的兜底主机（默认空，直接返回 404）；该主机也须在注册表中已登记。
    pub fallback_host: String,
}

impl Default for SiteMountConfig {
    fn default() -> Self {
        Self {
            cache_dir: PathBuf::from(DEFAULT_CACHE_DIR),
            fallback_host: String::new(),
        }
    }
}

config_section!(
    SiteMountConfig,
    owners = [crate::site_mount::SiteMountPlugin]
);

impl ConfigSection for SiteMountConfig {
    const NAMESPACE: &'static str = "site_mount";

    fn defaults() -> Value {
        json!({
            "cache_dir": "storage/site-cache",
            "fallback_host": "",
        })
    }

    fn validate(&self) -> Result<(), ConfigError> {
        validate_cache_dir(&self.cache_dir).map_err(config_error)?;
        validate_fallback_host(&self.fallback_host).map_err(config_error)
    }
}

pub(crate) fn validate_cache_dir(path: &std::path::Path) -> Result<(), SiteMountError> {
    if path.as_os_str().is_empty() {
        return Err(SiteMountError::Config(
            "cache_dir must not be empty".to_owned(),
        ));
    }
    Ok(())
}

pub(crate) fn validate_fallback_host(host: &str) -> Result<(), SiteMountError> {
    let trimmed = host.trim();
    if trimmed.is_empty() {
        return Ok(());
    }
    normalize_binding_host(trimmed).map(|_| ())
}

pub(crate) fn config_error(error: SiteMountError) -> ConfigError {
    ConfigError::section(SiteMountConfig::NAMESPACE, error.to_string())
}
