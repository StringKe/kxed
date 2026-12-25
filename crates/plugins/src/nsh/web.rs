use crate::nsh::NshWebConfig;
use kxed_core::AppErr;
use kxed_core::http::body::{Body, to_bytes};
use kxed_core::http::extract::{Path, Request, State};
use kxed_core::http::header::{CACHE_CONTROL, CONTENT_TYPE};
use kxed_core::http::response::{IntoResponse, Response};
use kxed_core::http::{HeaderValue, Router, StatusCode, any, get};
use std::path::{Component, Path as StdPath, PathBuf};
use std::sync::Arc;

#[derive(Clone)]
struct WebState {
    #[cfg(feature = "nsh-ssr")]
    ssr: Option<super::NshSsr>,
    dist_dir: Option<PathBuf>,
    dev_proxy_url: Option<String>,
    http_client: reqwest::Client,
}

/// 挂载 NSH Web 静态托管（`nsh package --target web`，含 `.wasm` MIME、带内容哈希的产物长缓存、`index.html` SPA 回退与路径穿越拦截）
/// 或本地 `nsh dev` 反向代理。
pub(crate) fn router(config: &NshWebConfig) -> Router {
    routes(
        config,
        #[cfg(feature = "nsh-ssr")]
        None,
    )
}

#[cfg(feature = "nsh-ssr")]
pub(super) fn ssr_router(config: &NshWebConfig, ssr: super::NshSsr) -> Router {
    routes(config, Some(ssr))
}

fn routes(config: &NshWebConfig, #[cfg(feature = "nsh-ssr")] ssr: Option<super::NshSsr>) -> Router {
    let state = Arc::new(WebState {
        #[cfg(feature = "nsh-ssr")]
        ssr,
        dist_dir: config.dist_dir.clone(),
        dev_proxy_url: config
            .dev_proxy_url
            .as_ref()
            .map(|u| u.trim_end_matches('/').to_owned()),
        http_client: reqwest::Client::new(),
    });
    let mount = config.mount_path.trim_end_matches('/');
    let root_path = if mount.is_empty() {
        "/".to_owned()
    } else {
        mount.to_owned()
    };
    let wildcard_path = format!("{mount}/{{*path}}");

    if state.dev_proxy_url.is_some() {
        Router::new()
            .route(&root_path, any(proxy_root))
            .route(&wildcard_path, any(proxy_wildcard))
            .with_state(state)
    } else {
        Router::new()
            .route(&root_path, get(serve_root))
            .route(&wildcard_path, get(serve_wildcard))
            .with_state(state)
    }
}

async fn serve_root(
    State(state): State<Arc<WebState>>,
    _request: Request,
) -> Result<Response, AppErr> {
    #[cfg(feature = "nsh-ssr")]
    if let Some(ssr) = state.ssr.as_ref().filter(|ssr| ssr.renders("/")) {
        return ssr.respond(_request).await;
    }
    serve_static(&state, "").await
}

async fn serve_wildcard(
    State(state): State<Arc<WebState>>,
    Path(path): Path<String>,
    _request: Request,
) -> Result<Response, AppErr> {
    #[cfg(feature = "nsh-ssr")]
    if let Some(ssr) = &state.ssr {
        let safe = sanitize_relative_path(&path)?;
        if !looks_like_static_asset(&safe) {
            // 不渲染的路由直接回未渲染的 index.html：不占渲染名额，也不经过加载器。
            if !ssr.renders(_request.uri().path()) {
                return serve_static(&state, "").await;
            }
            return ssr.respond(_request).await;
        }
    }
    serve_static(&state, &path).await
}

async fn serve_static(state: &WebState, rel_path: &str) -> Result<Response, AppErr> {
    let Some(root) = &state.dist_dir else {
        return Err(AppErr::not_found());
    };
    let safe_rel = sanitize_relative_path(rel_path)?;
    let candidate = if safe_rel.as_os_str().is_empty() {
        root.join("index.html")
    } else {
        root.join(&safe_rel)
    };
    let target = match tokio::fs::metadata(&candidate).await {
        Ok(meta) if meta.is_file() => candidate,
        _ => {
            // 仅对无扩展名或 HTML 路由执行 SPA 回退到 index.html；明确缺失的 .js/.wasm/.css 返回 404
            if looks_like_static_asset(&safe_rel) {
                return Err(AppErr::not_found());
            }
            root.join("index.html")
        }
    };
    let bytes = tokio::fs::read(&target)
        .await
        .map_err(|_| AppErr::not_found())?;
    let content_type = web_content_type(&target);
    // 只看托管目录内的相对路径：部署目录名里的时间戳或哈希不能让 `index.html` 变成长缓存。
    let cache_control = if target.strip_prefix(root).is_ok_and(is_content_hashed) {
        "public, max-age=31536000, immutable"
    } else {
        "no-cache"
    };
    let mut resp = (StatusCode::OK, bytes).into_response();
    resp.headers_mut()
        .insert(CONTENT_TYPE, HeaderValue::from_static(content_type));
    resp.headers_mut()
        .insert(CACHE_CONTROL, HeaderValue::from_static(cache_control));
    Ok(resp)
}

async fn proxy_root(State(state): State<Arc<WebState>>, req: Request) -> Result<Response, AppErr> {
    proxy_to_dev(&state, "", req).await
}

async fn proxy_wildcard(
    State(state): State<Arc<WebState>>,
    Path(path): Path<String>,
    req: Request,
) -> Result<Response, AppErr> {
    proxy_to_dev(&state, &path, req).await
}

async fn proxy_to_dev(state: &WebState, rel_path: &str, req: Request) -> Result<Response, AppErr> {
    let Some(upstream) = &state.dev_proxy_url else {
        return Err(AppErr::not_found());
    };
    let query = req
        .uri()
        .query()
        .map(|q| format!("?{q}"))
        .unwrap_or_default();
    let target_url = if rel_path.is_empty() {
        format!("{upstream}/{query}")
    } else {
        format!("{upstream}/{rel_path}{query}")
    };
    let method = req.method().clone();
    let body_bytes = to_bytes(req.into_body(), 16 * 1024 * 1024)
        .await
        .map_err(|err| AppErr::bad_request(format!("read proxy request body failed: {err}")))?;
    let upstream_resp = state
        .http_client
        .request(method, &target_url)
        .body(body_bytes)
        .send()
        .await
        .map_err(|err| AppErr::internal(format!("nsh dev proxy failed: {err}")))?;
    let status = upstream_resp.status();
    let content_type = upstream_resp.headers().get(CONTENT_TYPE).cloned();
    let bytes = upstream_resp
        .bytes()
        .await
        .map_err(|err| AppErr::internal(format!("read nsh dev response failed: {err}")))?;
    let mut resp = Response::builder()
        .status(status)
        .body(Body::from(bytes))
        .map_err(|err| AppErr::internal(err.to_string()))?;
    if let Some(ct) = content_type {
        resp.headers_mut().insert(CONTENT_TYPE, ct);
    }
    Ok(resp)
}

fn sanitize_relative_path(raw: &str) -> Result<PathBuf, AppErr> {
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

/// 文件名或所在目录名里带内容哈希才能长缓存：`nsh package` 产出 `nsh.3ba3676485.wasm`、`browser.51da39d2f0/`，
/// kxed 构建产出 `assets/kx.<sha256>.png`；`index.html`、`manifest.webmanifest`、`sw.js` 等固定名必须每次回源。
fn is_content_hashed(path: &StdPath) -> bool {
    path.components().any(|part| {
        part.as_os_str().to_str().is_some_and(|name| {
            name.split('.')
                .skip(1)
                .any(|token| token.len() >= 10 && token.bytes().all(|b| b.is_ascii_hexdigit()))
        })
    })
}

fn looks_like_static_asset(path: &StdPath) -> bool {
    let Some(ext) = path.extension().and_then(|e| e.to_str()) else {
        return false;
    };
    !ext.eq_ignore_ascii_case("html")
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
