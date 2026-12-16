use crate::web_ssr::bridge::SsrRequestBridge;
use crate::web_ssr::config::{
    DEFAULT_DEBUG_STACK_LIMIT_BYTES, DEFAULT_MEMORY_LIMIT_BYTES, DEFAULT_STACK_LIMIT_BYTES,
};
use crate::web_ssr::context::{KxedSsrContext, KxedSsrRequest, KxedSsrServerOnly, KxedSsrViewer};
use crate::web_ssr::error::WebSsrError;
use crate::web_ssr::runtime::{QuickJsSsrPool, SsrRuntime};
use kxed_core::plugin::AppState;
use kxed_core::AppCtx;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::path::{Component, Path};
use std::time::{Duration, Instant};
use url::Url;

const BLACKLISTED_SPECIFIERS: &[&str] = &[
    "fs",
    "fs/promises",
    "net",
    "http",
    "https",
    "http2",
    "os",
    "dgram",
    "child_process",
    "tls",
    "dns",
    "dns/promises",
    "dns_cache",
    "process",
    "cluster",
    "worker_threads",
    "vm",
    "inspector",
    "v8",
    "path",
    "tty",
    "zlib",
    "readline",
    "repl",
];

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct BuildIdManifest {
    build_id: String,
    ssr_sha256: String,
    #[serde(default)]
    files: BTreeMap<String, String>,
}

/// 启动期校验 `web/` 与 `server/` 产物完整性与 SHA-256 一致性。
#[derive(Clone, Debug)]
pub struct VerifiedBuild {
    pub build_id: String,
    pub index_html: String,
    pub ssr_source: String,
    pub ssr_sha256: String,
}

/// 构建期离线冒烟自检报告。
#[derive(Clone, Debug)]
pub struct SmokeCheckReport {
    pub ssr_sha256: String,
    pub html_bytes: usize,
    pub elapsed_ms: u64,
}

pub fn sha256_hex(bytes: &[u8]) -> String {
    const_hex::encode(Sha256::digest(bytes))
}

/// 启动期读取并校验 `dir/web/index.html`、`dir/server/ssr.js` 与 `dir/server/build-id` 的 SHA-256。
pub fn verify_dist_artifacts(dir: &Path) -> Result<VerifiedBuild, WebSsrError> {
    let web_dir = dir.join("web");
    let server_dir = dir.join("server");
    let index_bytes = std::fs::read(web_dir.join("index.html"))?;
    let ssr_bytes = std::fs::read(server_dir.join("ssr.js"))?;
    let build_id_raw = std::fs::read_to_string(server_dir.join("build-id"))?;

    let index_html = String::from_utf8(index_bytes.clone())
        .map_err(|err| WebSsrError::BuildMismatch(format!("web/index.html is not UTF-8: {err}")))?;
    let ssr_source = String::from_utf8(ssr_bytes.clone())
        .map_err(|err| WebSsrError::BuildMismatch(format!("server/ssr.js is not UTF-8: {err}")))?;
    if ssr_source.trim().is_empty() {
        return Err(WebSsrError::BuildMismatch(
            "server/ssr.js must not be empty".to_owned(),
        ));
    }

    let ssr_sha256 = sha256_hex(&ssr_bytes);
    let trimmed = build_id_raw.trim();
    let build_id = if trimmed.starts_with('{') {
        let manifest: BuildIdManifest = serde_json::from_str(trimmed).map_err(|err| {
            WebSsrError::BuildMismatch(format!("invalid server/build-id JSON: {err}"))
        })?;
        if !manifest.ssr_sha256.eq_ignore_ascii_case(&ssr_sha256) {
            return Err(WebSsrError::BuildMismatch(format!(
                "server/ssr.js SHA-256 mismatch: expected {}, got {ssr_sha256}",
                manifest.ssr_sha256
            )));
        }
        for (rel, expected) in &manifest.files {
            verify_relative_file_hash(dir, rel, expected)?;
        }
        manifest.build_id
    } else {
        if trimmed.len() != 64 || !trimmed.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(WebSsrError::BuildMismatch(
                "server/build-id must be a 64-char SHA-256 hex digest or JSON manifest".to_owned(),
            ));
        }
        let combined = {
            let mut hasher = Sha256::new();
            hasher.update(&ssr_bytes);
            hasher.update([0]);
            hasher.update(&index_bytes);
            const_hex::encode(hasher.finalize())
        };
        if !trimmed.eq_ignore_ascii_case(&combined) && !trimmed.eq_ignore_ascii_case(&ssr_sha256) {
            return Err(WebSsrError::BuildMismatch(format!(
                "build-id SHA-256 mismatch: expected {trimmed}, got combined={combined} ssr={ssr_sha256}"
            )));
        }
        trimmed.to_owned()
    };

    Ok(VerifiedBuild {
        build_id,
        index_html,
        ssr_source,
        ssr_sha256,
    })
}

fn verify_relative_file_hash(root: &Path, rel: &str, expected: &str) -> Result<(), WebSsrError> {
    let rel_path = Path::new(rel);
    if rel_path.components().any(|c| {
        matches!(
            c,
            Component::ParentDir | Component::RootDir | Component::Prefix(_)
        )
    }) {
        return Err(WebSsrError::BuildMismatch(format!(
            "unsafe file path in build-id: {rel}"
        )));
    }
    let bytes = std::fs::read(root.join(rel_path)).map_err(|err| {
        WebSsrError::BuildMismatch(format!("missing build-id artifact {rel}: {err}"))
    })?;
    let actual = sha256_hex(&bytes);
    if !actual.eq_ignore_ascii_case(expected) {
        return Err(WebSsrError::BuildMismatch(format!(
            "SHA-256 mismatch for {rel}: expected {expected}, got {actual}"
        )));
    }
    Ok(())
}

/// 静态扫描 `ssr.js`，拦截 `node:fs` / `node:net` / `node:child_process` 等黑名单模块导入。
pub fn scan_ssr_bundle_blacklisted_imports(source: &str) -> Result<(), WebSsrError> {
    for raw_quote in ['\'', '"'] {
        let mut rest = source;
        while let Some(idx) = rest.find(raw_quote) {
            let after_open = &rest[idx + 1..];
            let Some(end) = after_open.find(raw_quote) else {
                break;
            };
            let literal = &after_open[..end];
            let prefix = rest[..idx].trim_end();
            let looks_like_import = prefix.ends_with("from")
                || prefix.ends_with("import(")
                || prefix.ends_with("import")
                || prefix.ends_with("require(");
            if looks_like_import && is_blacklisted_specifier(literal) {
                return Err(WebSsrError::SandboxViolation(format!(
                    "blacklisted module import detected: {literal}"
                )));
            }
            rest = &after_open[end + 1..];
        }
    }
    Ok(())
}

fn is_blacklisted_specifier(specifier: &str) -> bool {
    let trimmed = specifier.trim();
    if let Some(after_node) = trimmed.strip_prefix("node:") {
        return BLACKLISTED_SPECIFIERS.contains(&after_node);
    }
    if let Some(after_llrt) = trimmed.strip_prefix("llrt:") {
        return BLACKLISTED_SPECIFIERS.contains(&after_llrt);
    }
    BLACKLISTED_SPECIFIERS.contains(&trimmed)
}

/// 冒烟自检的可选覆盖项；全部缺省时与固定空路由自检一致。
#[derive(Clone, Debug, Default)]
pub struct SmokeOptions {
    /// 替换默认请求 URL，同时作为桥接 origin。
    pub url: Option<String>,
    /// 替换空的 `context.plugins`。
    pub plugins: Option<BTreeMap<String, serde_json::Value>>,
    /// 覆盖 QuickJS 栈上限（字节）。
    pub stack_limit_bytes: Option<usize>,
}

/// `--request` 文件只读取这两处，其余字段保持冒烟默认值。
#[derive(Deserialize)]
struct SmokeRequestFile {
    url: Option<String>,
    context: Option<SmokeRequestContext>,
}

#[derive(Deserialize)]
struct SmokeRequestContext {
    plugins: Option<BTreeMap<String, serde_json::Value>>,
}

impl SmokeOptions {
    /// 由 CLI 参数构造：`request` 为 JSON 文件路径，`stack_limit` 必须为正数。
    pub async fn from_cli(
        request: Option<&Path>,
        stack_limit: Option<u64>,
    ) -> Result<Self, WebSsrError> {
        let mut options = Self::default();
        if let Some(limit) = stack_limit {
            options.stack_limit_bytes = Some(
                usize::try_from(limit)
                    .ok()
                    .filter(|bytes| *bytes > 0)
                    .ok_or_else(|| {
                        WebSsrError::Runtime(format!(
                            "--stack-limit must be a positive integer, got {limit}"
                        ))
                    })?,
            );
        }
        if let Some(path) = request {
            let raw = tokio::fs::read_to_string(path).await.map_err(|err| {
                WebSsrError::Runtime(format!("cannot read --request {}: {err}", path.display()))
            })?;
            let file: SmokeRequestFile = serde_json::from_str(&raw).map_err(|err| {
                WebSsrError::Runtime(format!("invalid --request {}: {err}", path.display()))
            })?;
            if let Some(url) = &file.url {
                Url::parse(url).map_err(|err| {
                    WebSsrError::InvalidOrigin(format!("--request url {url:?}: {err}"))
                })?;
            }
            options.url = file.url;
            options.plugins = file.context.and_then(|ctx| ctx.plugins);
        }
        Ok(options)
    }
}

/// 构建期离线 QuickJS 冒烟自检：静态黑名单导入扫描 + 白名单 `llrt_*` 沙箱空路由加载渲染。
pub async fn smoke_check_ssr_bundle(
    source: &str,
    options: SmokeOptions,
) -> Result<SmokeCheckReport, WebSsrError> {
    let started = Instant::now();
    scan_ssr_bundle_blacklisted_imports(source)?;
    // debug 构建的 JS 栈帧更大，默认值会在真实产物上溢出，故无覆盖时提升至 debug 默认栈限额。
    let smoke_stack_bytes = options
        .stack_limit_bytes
        .unwrap_or(if cfg!(debug_assertions) {
            DEFAULT_DEBUG_STACK_LIMIT_BYTES
        } else {
            DEFAULT_STACK_LIMIT_BYTES
        });
    let use_large_stack = cfg!(debug_assertions) || smoke_stack_bytes > 1024 * 1024;
    let pool = QuickJsSsrPool::new_with_stack_mode(
        source.to_owned(),
        1,
        DEFAULT_MEMORY_LIMIT_BYTES,
        smoke_stack_bytes,
        use_large_stack,
    )
    .await?;

    let ssr_sha256 = sha256_hex(source.as_bytes());
    let url = options
        .url
        .unwrap_or_else(|| "http://127.0.0.1/".to_owned());
    // origin 与请求 url 保持一致，避免桥接同源校验与自检请求不符。
    let origin = Url::parse(&url)
        .map_err(|err| WebSsrError::InvalidOrigin(format!("smoke url {url:?}: {err}")))?;
    let req = KxedSsrRequest {
        url,
        method: "GET".to_owned(),
        headers: BTreeMap::new(),
        cookies: BTreeMap::new(),
        context: KxedSsrContext {
            locale: "en".to_owned(),
            fallback_locale: "en".to_owned(),
            tenant: None,
            viewer: KxedSsrViewer::default(),
            flags: BTreeMap::new(),
            trace_id: "smoke-check".to_owned(),
            build_id: ssr_sha256.clone(),
            api_version: 1,
            server_only: KxedSsrServerOnly::default(),
            plugins: options.plugins.unwrap_or_default(),
        },
    };
    let app_ctx = AppCtx::new(AppState::default());
    let bridge = SsrRequestBridge::new(
        app_ctx,
        tokio::runtime::Handle::current(),
        origin,
        "smoke-check".to_owned(),
        1,
        32,
    );
    let result = pool.render(req, bridge, Duration::from_secs(2)).await;
    pool.shutdown().await;
    let result = result?;
    Ok(SmokeCheckReport {
        ssr_sha256,
        html_bytes: result.html.len(),
        elapsed_ms: started.elapsed().as_millis() as u64,
    })
}

/// 从磁盘路径读取 `ssr.js` 并执行构建期离线 QuickJS 冒烟自检。
pub async fn verify_ssr_bundle_file(
    path: impl AsRef<Path>,
    options: SmokeOptions,
) -> Result<SmokeCheckReport, WebSsrError> {
    let source = tokio::fs::read_to_string(path.as_ref()).await?;
    smoke_check_ssr_bundle(&source, options).await
}
