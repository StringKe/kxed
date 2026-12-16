use crate::web_ssr::context::{KxedSsrContext, KxedSsrResult};
use crate::web_ssr::cookie::SsrSetCookie;
use crate::web_ssr::hook::{
    SsrContributeCtx, SsrContributor, SsrDocumentHook, SsrDocumentHookCtx, SsrDocumentHookSlot,
};
use crate::web_ssr::smoke::sha256_hex;
use axum::http::header::{CACHE_CONTROL, CONTENT_TYPE, ETAG, IF_NONE_MATCH};
use axum::http::{HeaderMap, HeaderName, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use kxed_core::{AppCtx, AppErr};
use std::collections::BTreeMap;
use std::path::{Component, Path as StdPath, PathBuf};
use std::sync::Arc;

pub(crate) async fn serve_static_file(
    web_dir: &StdPath,
    safe_rel: &StdPath,
    request_headers: &HeaderMap,
) -> Result<Response, AppErr> {
    let candidate = web_dir.join(safe_rel);
    let meta = tokio::fs::metadata(&candidate)
        .await
        .map_err(|_| AppErr::not_found())?;
    if !meta.is_file() {
        return Err(AppErr::not_found());
    }
    let bytes = tokio::fs::read(&candidate)
        .await
        .map_err(|_| AppErr::not_found())?;
    let content_type = web_content_type(&candidate);
    let cache_control = if is_content_hashed(safe_rel) {
        "public, max-age=31536000, immutable"
    } else {
        "no-cache"
    };
    let etag = static_etag(&bytes);
    if matches_if_none_match(request_headers, &etag) {
        let mut resp = StatusCode::NOT_MODIFIED.into_response();
        resp.headers_mut().insert(ETAG, etag);
        resp.headers_mut()
            .insert(CACHE_CONTROL, HeaderValue::from_static(cache_control));
        return Ok(resp);
    }
    let mut resp = (StatusCode::OK, bytes).into_response();
    resp.headers_mut()
        .insert(CONTENT_TYPE, HeaderValue::from_static(content_type));
    resp.headers_mut()
        .insert(CACHE_CONTROL, HeaderValue::from_static(cache_control));
    resp.headers_mut().insert(ETAG, etag);
    Ok(resp)
}

fn static_etag(bytes: &[u8]) -> HeaderValue {
    let digest = sha256_hex(bytes);
    let quoted = format!("\"{}\"", &digest[..32]);
    HeaderValue::from_str(&quoted).expect("hex ETag is a valid header value")
}

/// 按 RFC 9110 弱比较规则匹配 `If-None-Match`（支持 `*`、逗号分隔列表及 `W/` 弱标签）。
fn matches_if_none_match(headers: &HeaderMap, etag: &HeaderValue) -> bool {
    let Ok(expected) = etag.to_str() else {
        return false;
    };
    let ours = expected.strip_prefix("W/").unwrap_or(expected);
    headers.get_all(IF_NONE_MATCH).iter().any(|value| {
        value.to_str().ok().is_some_and(|raw| {
            raw.split(',').map(str::trim).any(|candidate| {
                candidate == "*" || candidate.strip_prefix("W/").unwrap_or(candidate) == ours
            })
        })
    })
}

pub(crate) async fn run_contributors(
    contributors: &[Arc<dyn SsrContributor>],
    app_ctx: &AppCtx,
    url: &str,
    method: &str,
    headers: &HeaderMap,
    cookies: &BTreeMap<String, String>,
    ssr_ctx: &mut KxedSsrContext,
) -> Result<
    (
        Vec<String>,
        Vec<(HeaderName, HeaderValue)>,
        Vec<SsrSetCookie>,
    ),
    AppErr,
> {
    let mut hydrated = Vec::new();
    let mut extra_headers = Vec::new();
    let mut extra_cookies = Vec::new();

    for contrib in contributors {
        let contribute_ctx = SsrContributeCtx {
            app_ctx,
            url,
            method,
            headers,
            cookies,
            context: ssr_ctx,
        };
        let out = contrib.contribute(&contribute_ctx).await?;
        let ns = contrib.namespace().to_owned();
        if out.hydrate {
            hydrated.push(ns.clone());
        }
        ssr_ctx.plugins.insert(ns, out.data);
        extra_headers.extend(out.headers);
        extra_cookies.extend(out.cookies);
    }
    Ok((hydrated, extra_headers, extra_cookies))
}

pub(crate) async fn run_document_hooks(
    hooks: &[Arc<dyn SsrDocumentHook>],
    app_ctx: &AppCtx,
    url: &str,
    cookies: &BTreeMap<String, String>,
    ssr_ctx: &KxedSsrContext,
) -> Result<
    (
        BTreeMap<SsrDocumentHookSlot, String>,
        BTreeMap<String, String>,
    ),
    AppErr,
> {
    let mut html_slots: BTreeMap<SsrDocumentHookSlot, String> = BTreeMap::new();
    let mut html_attrs: BTreeMap<String, String> = BTreeMap::new();
    let csp_nonce = ssr_ctx.server_only.csp_nonce.as_deref();

    for hook in hooks {
        let hook_ctx = SsrDocumentHookCtx {
            app_ctx,
            url,
            cookies,
            context: ssr_ctx,
            csp_nonce,
        };
        let out = hook.render(&hook_ctx).await?;
        if !out.html.is_empty() {
            html_slots
                .entry(hook.slot())
                .or_default()
                .push_str(&out.html);
        }
        if hook.slot() == SsrDocumentHookSlot::HtmlAttrs {
            html_attrs.extend(out.attrs);
        }
    }
    Ok((html_slots, html_attrs))
}

pub(crate) fn apply_extra_headers(
    target: &mut HeaderMap,
    contrib_headers: &[(HeaderName, HeaderValue)],
    result: &KxedSsrResult,
    meta_headers: &BTreeMap<String, String>,
) -> Result<(), AppErr> {
    for (name, val) in contrib_headers {
        target.append(name.clone(), val.clone());
    }
    if let Some(headers) = &result.headers {
        insert_validated_map(target, headers)?;
    }
    insert_validated_map(target, meta_headers)?;
    Ok(())
}

fn insert_validated_map(
    target: &mut HeaderMap,
    headers: &BTreeMap<String, String>,
) -> Result<(), AppErr> {
    for (k, v) in headers {
        let lower = k.trim().to_ascii_lowercase();
        if matches!(
            lower.as_str(),
            "set-cookie" | "content-length" | "transfer-encoding" | "connection" | "host"
        ) {
            continue;
        }
        let name = HeaderName::from_bytes(k.as_bytes())
            .map_err(|err| AppErr::internal(format!("invalid SSR header name {k}: {err}")))?;
        let val = HeaderValue::from_str(v)
            .map_err(|err| AppErr::internal(format!("invalid SSR header value for {k}: {err}")))?;
        target.insert(name, val);
    }
    Ok(())
}

pub(crate) fn sanitize_relative_path(raw: &str) -> Result<PathBuf, AppErr> {
    if raw.contains('\0') || raw.contains('\\') {
        return Err(AppErr::bad_request("invalid path"));
    }
    let mut out = PathBuf::new();
    for component in StdPath::new(raw.trim_start_matches('/')).components() {
        match component {
            Component::Normal(seg) => out.push(seg),
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                return Err(AppErr::bad_request("path traversal rejected"));
            }
        }
    }
    Ok(out)
}

pub(crate) fn looks_like_static_asset(path: &StdPath) -> bool {
    let Some(ext) = path.extension().and_then(|e| e.to_str()) else {
        return false;
    };
    !ext.eq_ignore_ascii_case("html")
}

/// 仅在文件名包含明确内容哈希（点分隔哈希段或 `assets/` 下 `-<hash>` 混合熵后缀）时标记为 `immutable`，
/// 避免将 `assets/icon-192.png`、`assets/font-semibold.woff2` 等普通连字符静态资源误标为永久缓存。
pub(crate) fn is_content_hashed(path: &StdPath) -> bool {
    let Some(file_name) = path.file_name().and_then(|name| name.to_str()) else {
        return false;
    };
    let base_name = strip_packaging_ext(file_name);
    let mut dot_parts = base_name.split('.');
    let _first = dot_parts.next();
    let rest: Vec<&str> = dot_parts.collect();
    if rest.len() >= 2
        && rest[..rest.len() - 1]
            .iter()
            .any(|token| looks_like_hash_token(token))
    {
        return true;
    }
    if is_under_assets_dir(path) {
        let stem = base_name
            .rsplit_once('.')
            .map(|(stem, _)| stem)
            .unwrap_or(base_name);
        if let Some((_, suffix)) = stem.rsplit_once('-') {
            return looks_like_hash_token(suffix);
        }
    }
    false
}

fn strip_packaging_ext(file_name: &str) -> &str {
    for suffix in [".map", ".gz", ".br"] {
        if let Some(stripped) = file_name.strip_suffix(suffix) {
            if stripped.contains('.') {
                return stripped;
            }
        }
    }
    file_name
}

fn is_under_assets_dir(path: &StdPath) -> bool {
    matches!(
        path.components().next(),
        Some(Component::Normal(seg)) if seg == "assets"
    )
}

fn looks_like_hash_token(token: &str) -> bool {
    if !(8..=64).contains(&token.len())
        || !token
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_')
    {
        return false;
    }
    let has_digit = token.bytes().any(|b| b.is_ascii_digit());
    let has_upper = token.bytes().any(|b| b.is_ascii_uppercase());
    let has_lower = token.bytes().any(|b| b.is_ascii_lowercase());
    (has_digit && (has_upper || has_lower)) || (has_upper && has_lower)
}

pub(crate) fn web_content_type(path: &StdPath) -> &'static str {
    match path
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase)
        .as_deref()
    {
        Some("wasm") => "application/wasm",
        Some("js" | "mjs") => "application/javascript; charset=utf-8",
        Some("css") => "text/css; charset=utf-8",
        Some("html" | "htm") => "text/html; charset=utf-8",
        Some("json") => "application/json; charset=utf-8",
        Some("webmanifest") => "application/manifest+json; charset=utf-8",
        Some("svg") => "image/svg+xml",
        Some("png") => "image/png",
        Some("jpg" | "jpeg") => "image/jpeg",
        Some("webp") => "image/webp",
        Some("woff2") => "font/woff2",
        Some("woff") => "font/woff",
        Some("ttf") => "font/ttf",
        Some("ico") => "image/x-icon",
        _ => "application/octet-stream",
    }
}

pub(crate) fn collect_framework_auth_cookies(ctx: &kxed_core::plugin::PluginRun) -> Vec<String> {
    #[cfg(feature = "session")]
    if let (Ok(session_cfg), Ok(app_cfg)) = (
        ctx.config::<crate::session::SessionConfig>(),
        ctx.config::<kxed_core::crypto::AppConfig>(),
    ) {
        return vec![
            session_cfg.cookie.name.clone(),
            app_cfg.cookie_name(&session_cfg.cookie.name),
        ];
    }
    let _ = ctx;
    Vec::new()
}

pub(crate) async fn collect_declared_features(ctx: &kxed_core::plugin::PluginRun) -> Vec<String> {
    #[cfg(feature = "settings")]
    if let Some(features) = ctx.app_state().get::<crate::settings::Features>() {
        if let Ok(list) = features.list().await {
            return list.into_iter().map(|entry| entry.name).collect();
        }
    }
    let _ = ctx;
    Vec::new()
}
