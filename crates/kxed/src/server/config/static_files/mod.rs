mod immutable;
mod spa;

#[cfg(feature = "static-files")]
pub(crate) use immutable::IMMUTABLE_MATCH;
pub(crate) use spa::StaticSpa;

use super::{ConfigError, ConfigSection, config_error};
use kxed_core::http::HeaderValue;
use spa::{SpaEntrySection, SpaSection};
use std::collections::HashSet;
use std::path::PathBuf;

/// `static_files` namespace：把本地目录挂到公网 HTTP 路由前缀下，或托管一个或多个 SPA，页面请求未命中文件时回落 `index`。
#[derive(serde::Deserialize)]
pub(crate) struct StaticFilesConfig {
    #[serde(default)]
    mounts: Vec<MountSection>,
    #[serde(default)]
    spa: SpaSection,
    #[serde(default)]
    spas: Vec<SpaEntrySection>,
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

fn default_cache_control() -> String {
    "public, max-age=3600".to_owned()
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
                "immutable": ["assets/**"],
                "api_prefixes": ["/_rpc", "/_livecell"],
                "csp": "",
                "precompressed": [],
                "clean_urls": false,
                "fallback_extensions": [],
                "navigation_accept_any": false
            },
            "spas": []
        })
    }

    fn validate(&self) -> Result<(), ConfigError> {
        self.mounts()?;
        self.spas()?;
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

    pub(crate) fn spas(&self) -> Result<Vec<StaticSpa>, ConfigError> {
        let mut out = Vec::with_capacity(self.spas.len() + 1);
        let mut seen: HashSet<(Option<String>, String)> = HashSet::new();
        if let Some(primary) = self.spa.parse()? {
            seen.insert((primary.host.clone(), primary.route.clone()));
            out.push(primary);
        }
        for (index, entry) in self.spas.iter().enumerate() {
            let parsed = entry.parse(index)?;
            let key = (parsed.host.clone(), parsed.route.clone());
            if !seen.insert(key) {
                return Err(error(format!(
                    "spas[{index}] duplicates (host, route) with another SPA entry"
                )));
            }
            out.push(parsed);
        }
        if !out.is_empty() && !cfg!(feature = "static-files") {
            return Err(error("spa requires kxed built with feature static-files"));
        }
        Ok(out)
    }
}

pub(super) fn parse_precompressed(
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
                )));
            }
        };
        *slot = true;
    }
    Ok((gzip, br, zstd))
}

pub(super) fn is_literal_path_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || matches!(byte, b'/' | b'-' | b'_' | b'.' | b'~')
}

pub(super) fn is_literal_prefix(value: &str) -> bool {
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

/// 路由前缀只收字面路径：`{param}` 与 `*` 通配会让挂载点与业务路由的冲突无法在配置期判断。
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

pub(super) fn error(message: impl Into<String>) -> ConfigError {
    config_error(StaticFilesConfig::NAMESPACE, message)
}
