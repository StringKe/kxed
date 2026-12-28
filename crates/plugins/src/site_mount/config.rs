use crate::site_mount::SiteMountError;
use crate::site_mount::host::normalize_binding_host;
use kxed_core::{ConfigError, ConfigSection, config_section, is_path_rule};
use serde::Deserialize;
use serde_json::{Value, json};
use std::path::PathBuf;

const DEFAULT_CACHE_DIR: &str = "storage/site-cache";

/// `site_mount.*`：本机产物缓存目录、未登记主机名兜底主机与匿名路径暴露策略。
#[derive(Clone, Debug, Deserialize)]
#[serde(default, deny_unknown_fields)]
#[non_exhaustive]
pub struct SiteMountConfig {
    /// 从对象存储拉取并校验后的产物缓存目录（默认 `storage/site-cache`）。
    pub cache_dir: PathBuf,
    /// 未登记主机名转发的兜底主机（默认空，直接返回 404）；该主机也须在注册表中已登记。
    pub fallback_host: String,
    /// 是否将整站（`"/"` 前缀）登记到 `AnonymousPaths` 允许匿名访问（默认 `false`；混合 API 进程建议改用 `public_paths` 或 `SitePolicy::Anonymous`）。
    pub public: bool,
    /// 显式登记为匿名访问的路径前缀列表（如 `["/assets", "/docs"]`），避免整站放行使同进程 `/api/*` 也可匿名访问。
    pub public_paths: Vec<String>,
}

impl Default for SiteMountConfig {
    fn default() -> Self {
        Self {
            cache_dir: PathBuf::from(DEFAULT_CACHE_DIR),
            fallback_host: String::new(),
            public: false,
            public_paths: Vec::new(),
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
            "public": false,
            "public_paths": [],
        })
    }

    fn validate(&self) -> Result<(), ConfigError> {
        validate_cache_dir(&self.cache_dir).map_err(config_error)?;
        validate_fallback_host(&self.fallback_host).map_err(config_error)?;
        validate_public_paths(&self.public_paths).map_err(config_error)
    }
}

pub(crate) fn validate_cache_dir(path: &std::path::Path) -> Result<(), SiteMountError> {
    if path.as_os_str().is_empty() {
        return Err(SiteMountError::Config(
            "cache_dir must not be empty".to_owned(),
        ));
    }
    if path.exists() && !path.is_dir() {
        return Err(SiteMountError::Config(format!(
            "cache_dir {} exists and is not a directory",
            path.display()
        )));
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

pub(crate) fn validate_public_paths(paths: &[String]) -> Result<(), SiteMountError> {
    for path in paths {
        if !is_path_rule(path) {
            return Err(SiteMountError::Config(format!(
                "public_paths entry {path:?} is not a valid path rule"
            )));
        }
    }
    Ok(())
}

pub(crate) fn config_error(error: SiteMountError) -> ConfigError {
    ConfigError::section(SiteMountConfig::NAMESPACE, error.to_string())
}
