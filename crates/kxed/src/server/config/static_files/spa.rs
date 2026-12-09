use super::{error, is_literal_path_byte, is_literal_prefix, parse_precompressed, ConfigError};
use axum::http::HeaderValue;
use std::path::{Component, Path, PathBuf};

/// `static_files.spa.csp` / `spas[].csp` 留空时的默认 SPA CSP，不放宽全局 `default-src 'none'`。
pub(crate) const DEFAULT_SPA_CSP: &str = "default-src 'self'; script-src 'self'; style-src 'self'; img-src 'self' data:; font-src 'self'; connect-src 'self'; base-uri 'none'; frame-ancestors 'none'";

/// 禁止列入 `fallback_extensions` 的静态资源后缀，防止 MIME 混淆与缓存毒化。
const FORBIDDEN_FALLBACK_EXTENSIONS: &[&str] = &[
    ".js", ".mjs", ".cjs", ".css", ".json", ".map", ".wasm", ".png", ".jpg", ".jpeg", ".gif",
    ".webp", ".avif", ".svg", ".ico", ".woff", ".woff2", ".ttf", ".otf", ".mp3", ".mp4", ".webm",
    ".atlas", ".skel",
];

#[derive(serde::Deserialize)]
struct SpaCommonSection {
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
    #[serde(default)]
    clean_urls: bool,
    #[serde(default)]
    fallback_extensions: Vec<String>,
}

impl Default for SpaCommonSection {
    fn default() -> Self {
        Self {
            index: default_spa_index(),
            assets_prefix: default_spa_assets_prefix(),
            api_prefixes: default_spa_api_prefixes(),
            csp: String::new(),
            precompressed: Vec::new(),
            clean_urls: false,
            fallback_extensions: Vec::new(),
        }
    }
}

#[derive(Default, serde::Deserialize)]
pub(super) struct SpaSection {
    #[serde(default)]
    dir: Option<String>,
    #[serde(flatten)]
    common: SpaCommonSection,
}

#[derive(serde::Deserialize)]
pub(super) struct SpaEntrySection {
    #[serde(default = "default_spa_route")]
    route: String,
    #[serde(default)]
    host: Option<String>,
    dir: String,
    #[serde(flatten)]
    common: SpaCommonSection,
}

/// 单项已校验 SPA 配置（来自 `static_files.spa` 或 `static_files.spas[]`）。
#[cfg_attr(not(feature = "static-files"), allow(dead_code))]
#[derive(Clone, Debug)]
pub(crate) struct StaticSpa {
    pub(crate) source: String,
    pub(crate) route: String,
    pub(crate) host: Option<String>,
    pub(crate) dir: PathBuf,
    pub(crate) index: PathBuf,
    /// 规范化后的前导 `/` 前缀（如 `"/assets"`），按段边界判定不可变缓存。
    pub(crate) assets_prefix: String,
    pub(crate) api_prefixes: Vec<String>,
    pub(crate) csp: HeaderValue,
    pub(crate) precompressed_gzip: bool,
    pub(crate) precompressed_br: bool,
    pub(crate) precompressed_zstd: bool,
    pub(crate) clean_urls: bool,
    pub(crate) fallback_extensions: Vec<String>,
}

fn default_spa_route() -> String {
    "/".to_owned()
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

impl SpaSection {
    pub(super) fn parse(&self) -> Result<Option<StaticSpa>, ConfigError> {
        let fields = self.common.parse("spa")?;
        let Some(dir) = self
            .dir
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
        else {
            return Ok(None);
        };
        Ok(Some(fields.into_spa(
            "static_files.spa".to_owned(),
            "/".to_owned(),
            None,
            PathBuf::from(dir),
        )))
    }
}

impl SpaEntrySection {
    pub(super) fn parse(&self, index: usize) -> Result<StaticSpa, ConfigError> {
        let prefix = format!("spas[{index}]");
        let route = spa_route(&format!("{prefix}.route"), &self.route)?;
        let host = spa_host(&format!("{prefix}.host"), self.host.as_deref())?;
        let dir = self.dir.trim();
        if dir.is_empty() {
            return Err(error(format!("{prefix}.dir is required")));
        }
        let fields = self.common.parse(&prefix)?;
        Ok(fields.into_spa(
            format!("static_files.{prefix}"),
            route,
            host,
            PathBuf::from(dir),
        ))
    }
}

struct CommonSpaFields {
    index: PathBuf,
    assets_prefix: String,
    api_prefixes: Vec<String>,
    csp: HeaderValue,
    precompressed_gzip: bool,
    precompressed_br: bool,
    precompressed_zstd: bool,
    clean_urls: bool,
    fallback_extensions: Vec<String>,
}

impl CommonSpaFields {
    fn into_spa(
        self,
        source: String,
        route: String,
        host: Option<String>,
        dir: PathBuf,
    ) -> StaticSpa {
        StaticSpa {
            source,
            route,
            host,
            dir,
            index: self.index,
            assets_prefix: self.assets_prefix,
            api_prefixes: self.api_prefixes,
            csp: self.csp,
            precompressed_gzip: self.precompressed_gzip,
            precompressed_br: self.precompressed_br,
            precompressed_zstd: self.precompressed_zstd,
            clean_urls: self.clean_urls,
            fallback_extensions: self.fallback_extensions,
        }
    }
}

impl SpaCommonSection {
    fn parse(&self, prefix: &str) -> Result<CommonSpaFields, ConfigError> {
        let index = spa_index(&format!("{prefix}.index"), &self.index)?;
        let assets_prefix =
            spa_assets_prefix(&format!("{prefix}.assets_prefix"), &self.assets_prefix)?;
        let mut api_prefixes = Vec::with_capacity(self.api_prefixes.len());
        for (position, item) in self.api_prefixes.iter().enumerate() {
            api_prefixes.push(spa_api_prefix(prefix, position, item)?);
        }
        let csp = match self.csp.trim() {
            "" => HeaderValue::from_static(DEFAULT_SPA_CSP),
            value => HeaderValue::from_str(value)
                .map_err(|_| error(format!("{prefix}.csp must be a valid header value")))?,
        };
        let (gzip, br, zstd) =
            parse_precompressed(&format!("{prefix}.precompressed"), &self.precompressed)?;
        let fallback_extensions = spa_fallback_extensions(
            &format!("{prefix}.fallback_extensions"),
            &self.fallback_extensions,
        )?;
        Ok(CommonSpaFields {
            index,
            assets_prefix,
            api_prefixes,
            csp,
            precompressed_gzip: gzip,
            precompressed_br: br,
            precompressed_zstd: zstd,
            clean_urls: self.clean_urls,
            fallback_extensions,
        })
    }
}

fn spa_route(field: &str, value: &str) -> Result<String, ConfigError> {
    if value
        .bytes()
        .any(|byte| byte.is_ascii_whitespace() || byte.is_ascii_control())
        || !value.starts_with('/')
    {
        return Err(error(format!(
            "{field} must start with / and contain no whitespace or .."
        )));
    }
    if value == "/" {
        return Ok("/".to_owned());
    }
    let normalized = value.trim_end_matches('/');
    if normalized.is_empty() || !is_literal_prefix(normalized) {
        return Err(error(format!(
            "{field} must be a literal path prefix starting with / and without .."
        )));
    }
    Ok(normalized.to_owned())
}

fn spa_host(field: &str, value: Option<&str>) -> Result<Option<String>, ConfigError> {
    let Some(raw) = value else {
        return Ok(None);
    };
    let normalized = crate::protocol::normalize_host_binding(raw).map_err(|_| {
        error(format!(
            "{field} must be a bare host name without scheme, path, port, wildcard, or whitespace"
        ))
    })?;
    Ok(Some(normalized))
}

fn spa_fallback_extensions(field: &str, values: &[String]) -> Result<Vec<String>, ConfigError> {
    let mut out = Vec::with_capacity(values.len());
    for (position, raw) in values.iter().enumerate() {
        let valid_shape = (2..=16).contains(&raw.len())
            && raw.starts_with('.')
            && raw[1..].bytes().all(|byte| byte.is_ascii_alphanumeric());
        if !valid_shape {
            return Err(error(format!(
                "{field}[{position}] must start with . and contain 1..=15 ASCII alphanumeric characters"
            )));
        }
        let lowered = raw.to_ascii_lowercase();
        if FORBIDDEN_FALLBACK_EXTENSIONS.contains(&lowered.as_str()) {
            return Err(error(format!(
                "{field}[{position}] cannot use a static asset extension"
            )));
        }
        if !out.contains(&lowered) {
            out.push(lowered);
        }
    }
    Ok(out)
}

fn spa_index(field: &str, value: &str) -> Result<PathBuf, ConfigError> {
    let value = value.trim();
    if value.is_empty() || value.contains('\\') {
        return Err(error(format!(
            "{field} must be a relative file path without parent segments"
        )));
    }
    let path = Path::new(value);
    let mut has_normal = false;
    for component in path.components() {
        match component {
            Component::Normal(_) => has_normal = true,
            _ => {
                return Err(error(format!(
                    "{field} must be a relative file path without parent segments"
                )))
            }
        }
    }
    if !has_normal {
        return Err(error(format!(
            "{field} must be a relative file path without parent segments"
        )));
    }
    Ok(path.to_path_buf())
}

fn spa_assets_prefix(field: &str, value: &str) -> Result<String, ConfigError> {
    let trimmed = value.trim().trim_matches('/');
    let literal = trimmed.bytes().all(is_literal_path_byte);
    let well_formed = !trimmed.is_empty()
        && !trimmed.contains("//")
        && !trimmed
            .split('/')
            .any(|segment| segment.is_empty() || segment == "." || segment == "..");
    if !(literal && well_formed) {
        return Err(error(format!(
            "{field} must be a non-empty literal relative path prefix such as assets"
        )));
    }
    Ok(format!("/{trimmed}"))
}

fn spa_api_prefix(prefix: &str, index: usize, value: &str) -> Result<String, ConfigError> {
    let value = value.trim();
    if !is_literal_prefix(value) {
        return Err(error(format!(
            "{prefix}.api_prefixes[{index}] must be a literal path prefix starting with / and not /"
        )));
    }
    Ok(value.to_owned())
}
