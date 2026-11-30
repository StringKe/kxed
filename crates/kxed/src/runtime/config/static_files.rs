use super::{config_error, ConfigError, ConfigSection};
use axum::http::HeaderValue;
use std::path::{Component, Path, PathBuf};

/// `static_files.spa.csp` 留空时的默认 SPA CSP，不放宽全局 `default-src 'none'`。
pub(crate) const DEFAULT_SPA_CSP: &str = "default-src 'self'; script-src 'self'; style-src 'self'; img-src 'self' data:; font-src 'self'; connect-src 'self'; base-uri 'none'; frame-ancestors 'none'";

/// `static_files` namespace：把本地目录挂到公网 HTTP 路由前缀下，或作为 SPA 兜底托管。
#[derive(serde::Deserialize)]
pub(crate) struct StaticFilesConfig {
    #[serde(default)]
    mounts: Vec<MountSection>,
    #[serde(default)]
    spa: SpaSection,
}

#[derive(serde::Deserialize)]
struct MountSection {
    route: String,
    dir: PathBuf,
    #[serde(default = "default_cache_control")]
    cache_control: String,
    #[serde(default)]
    index_html: bool,
    #[serde(default)]
    precompressed: Vec<String>,
}

#[derive(serde::Deserialize)]
struct SpaSection {
    #[serde(default)]
    dir: Option<String>,
    #[serde(default = "default_spa_index")]
    index: String,
    #[serde(default = "default_spa_assets_prefix")]
    assets_prefix: String,
    #[serde(default = "default_spa_api_prefixes")]
    api_prefixes: Vec<String>,
    #[serde(default)]
    csp: String,
    #[serde(default)]
    precompressed: Vec<String>,
}

impl Default for SpaSection {
    fn default() -> Self {
        Self {
            dir: None,
            index: default_spa_index(),
            assets_prefix: default_spa_assets_prefix(),
            api_prefixes: default_spa_api_prefixes(),
            csp: String::new(),
            precompressed: Vec::new(),
        }
    }
}

/// `static_files.mounts[]` 中的一项，由 `protocol::http::static_files::mount` 挂进公网 router。
#[cfg_attr(not(feature = "static-files"), allow(dead_code))]
#[derive(Clone, Debug)]
pub(crate) struct StaticMount {
    pub(crate) route: String,
    pub(crate) dir: PathBuf,
    /// 空字符串配置表示不写 `Cache-Control`。
    pub(crate) cache_control: Option<HeaderValue>,
    pub(crate) index_html: bool,
    pub(crate) precompressed_gzip: bool,
    pub(crate) precompressed_br: bool,
    pub(crate) precompressed_zstd: bool,
}

/// `static_files.spa` 的已校验配置，设置 `dir` 即启用 SPA 托管与回退。
#[cfg_attr(not(feature = "static-files"), allow(dead_code))]
#[derive(Clone, Debug)]
pub(crate) struct StaticSpa {
    pub(crate) dir: PathBuf,
    pub(crate) index: PathBuf,
    /// 规范化后的前导 `/` 前缀（如 `"/assets"`），按段边界判定不可变缓存。
    pub(crate) assets_prefix: String,
    pub(crate) api_prefixes: Vec<String>,
    pub(crate) csp: HeaderValue,
    pub(crate) precompressed_gzip: bool,
    pub(crate) precompressed_br: bool,
    pub(crate) precompressed_zstd: bool,
}

fn default_cache_control() -> String {
    "public, max-age=3600".to_owned()
}

fn default_spa_index() -> String {
    "index.html".to_owned()
}

fn default_spa_assets_prefix() -> String {
    "assets".to_owned()
}

fn default_spa_api_prefixes() -> Vec<String> {
    vec!["/_rpc".to_owned(), "/_livecell".to_owned()]
}

kxed_core::config_section!(StaticFilesConfig);

impl ConfigSection for StaticFilesConfig {
    const NAMESPACE: &'static str = "static_files";

    fn defaults() -> serde_json::Value {
        serde_json::json!({
            "mounts": [],
            "spa": {
                "dir": null,
                "index": "index.html",
                "assets_prefix": "assets",
                "api_prefixes": ["/_rpc", "/_livecell"],
                "csp": "",
                "precompressed": []
            }
        })
    }

    fn validate(&self) -> Result<(), ConfigError> {
        self.mounts()?;
        self.spa()?;
        Ok(())
    }
}

impl StaticFilesConfig {
    pub(crate) fn mounts(&self) -> Result<Vec<StaticMount>, ConfigError> {
        if !self.mounts.is_empty() && !cfg!(feature = "static-files") {
            return Err(error(
                "mounts requires kxed built with feature static-files",
            ));
        }
        let mut mounts: Vec<StaticMount> = Vec::with_capacity(self.mounts.len());
        for (index, mount) in self.mounts.iter().enumerate() {
            let route = route(index, &mount.route)?;
            if mounts.iter().any(|existing| existing.route == route) {
                return Err(error(format!("mounts[{index}].route is mounted twice")));
            }
            if mount.dir.as_os_str().is_empty() {
                return Err(error(format!("mounts[{index}].dir is required")));
            }
            let cache_control = match mount.cache_control.trim() {
                "" => None,
                value => Some(HeaderValue::from_str(value).map_err(|_| {
                    error(format!(
                        "mounts[{index}].cache_control must be a valid header value"
                    ))
                })?),
            };
            let (gzip, br, zstd) = parse_precompressed(
                &format!("mounts[{index}].precompressed"),
                &mount.precompressed,
            )?;
            mounts.push(StaticMount {
                route,
                dir: mount.dir.clone(),
                cache_control,
                index_html: mount.index_html,
                precompressed_gzip: gzip,
                precompressed_br: br,
                precompressed_zstd: zstd,
            });
        }
        Ok(mounts)
    }

    pub(crate) fn spa(&self) -> Result<Option<StaticSpa>, ConfigError> {
        let index = spa_index(&self.spa.index)?;
        let assets_prefix = spa_assets_prefix(&self.spa.assets_prefix)?;
        let mut api_prefixes = Vec::with_capacity(self.spa.api_prefixes.len());
        for (position, prefix) in self.spa.api_prefixes.iter().enumerate() {
            api_prefixes.push(spa_api_prefix(position, prefix)?);
        }
        let csp = match self.spa.csp.trim() {
            "" => HeaderValue::from_static(DEFAULT_SPA_CSP),
            value => HeaderValue::from_str(value)
                .map_err(|_| error("spa.csp must be a valid header value"))?,
        };
        let (gzip, br, zstd) = parse_precompressed("spa.precompressed", &self.spa.precompressed)?;
        let Some(dir) = self
            .spa
            .dir
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
        else {
            return Ok(None);
        };
        if !cfg!(feature = "static-files") {
            return Err(error("spa requires kxed built with feature static-files"));
        }
        Ok(Some(StaticSpa {
            dir: PathBuf::from(dir),
            index,
            assets_prefix,
            api_prefixes,
            csp,
            precompressed_gzip: gzip,
            precompressed_br: br,
            precompressed_zstd: zstd,
        }))
    }
}

fn parse_precompressed(
    field: &str,
    encodings: &[String],
) -> Result<(bool, bool, bool), ConfigError> {
    let (mut gzip, mut br, mut zstd) = (false, false, false);
    for (position, encoding) in encodings.iter().enumerate() {
        let slot = match encoding.trim() {
            "gzip" => &mut gzip,
            "br" => &mut br,
            "zstd" => &mut zstd,
            _ => {
                return Err(error(format!(
                    "{field}[{position}] must be one of gzip, br, zstd"
                )))
            }
        };
        *slot = true;
    }
    Ok((gzip, br, zstd))
}

fn spa_index(value: &str) -> Result<PathBuf, ConfigError> {
    let value = value.trim();
    if value.is_empty() || value.contains('\\') {
        return Err(error(
            "spa.index must be a relative file path without parent segments",
        ));
    }
    let path = Path::new(value);
    let mut has_normal = false;
    for component in path.components() {
        match component {
            Component::Normal(_) => has_normal = true,
            _ => {
                return Err(error(
                    "spa.index must be a relative file path without parent segments",
                ))
            }
        }
    }
    if !has_normal {
        return Err(error(
            "spa.index must be a relative file path without parent segments",
        ));
    }
    Ok(path.to_path_buf())
}

fn spa_assets_prefix(value: &str) -> Result<String, ConfigError> {
    let trimmed = value.trim().trim_matches('/');
    let literal = trimmed.bytes().all(is_literal_path_byte);
    let well_formed = !trimmed.is_empty()
        && !trimmed.contains("//")
        && !trimmed
            .split('/')
            .any(|segment| segment.is_empty() || segment == "." || segment == "..");
    if !(literal && well_formed) {
        return Err(error(
            "spa.assets_prefix must be a non-empty literal relative path prefix such as assets",
        ));
    }
    Ok(format!("/{trimmed}"))
}

fn spa_api_prefix(index: usize, value: &str) -> Result<String, ConfigError> {
    let value = value.trim();
    if !is_literal_prefix(value) {
        return Err(error(format!(
            "spa.api_prefixes[{index}] must be a literal path prefix starting with / and not /"
        )));
    }
    Ok(value.to_owned())
}

fn is_literal_path_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || matches!(byte, b'/' | b'-' | b'_' | b'.' | b'~')
}

fn is_literal_prefix(value: &str) -> bool {
    let literal = value.bytes().all(is_literal_path_byte);
    let well_formed = value.len() > 1
        && value.starts_with('/')
        && !value.ends_with('/')
        && !value.contains("//")
        && !value
            .split('/')
            .any(|segment| segment == "." || segment == "..");
    literal && well_formed
}

/// 路由前缀只收字面路径：axum 的 `{param}` 与 `*` 通配会让挂载点与业务路由的冲突无法在配置期判断。
/// 根前缀 `/` 不收，它只能落在 fallback 上，会静默顶替应用自己的 fallback。
fn route(index: usize, value: &str) -> Result<String, ConfigError> {
    let value = value.trim();
    if !is_literal_prefix(value) {
        return Err(error(format!(
            "mounts[{index}].route must be a literal path prefix such as /assets (not / and without a trailing slash)"
        )));
    }
    let reserved = ["/healthz", "/readyz", "/metrics"]
        .iter()
        .any(|path| value == *path || value.starts_with(&format!("{path}/")));
    if reserved {
        return Err(error(format!(
            "mounts[{index}].route must not use /healthz, /readyz, or /metrics"
        )));
    }
    Ok(value.to_owned())
}

fn error(message: impl Into<String>) -> ConfigError {
    config_error(StaticFilesConfig::NAMESPACE, message)
}
