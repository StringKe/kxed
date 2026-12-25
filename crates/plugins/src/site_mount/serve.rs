use crate::site_mount::SiteMountState;
use crate::site_mount::cache::load_verified_bytes;
use crate::site_mount::hook::SiteMountHtmlRequest;
use crate::site_mount::host::request_host;
use crate::site_mount::manifest::load_manifest;
use crate::site_mount::path::parse_path;
use crate::site_mount::registry::Resolved;
use crate::site_mount::response::respond_static;
use bytes::Bytes;
use kxed_core::AppErr;
use kxed_core::http::extract::{Request, State};
use kxed_core::http::header::ALLOW;
use kxed_core::http::response::{IntoResponse, Response};
use kxed_core::http::{HeaderMap, HeaderValue, Method, Router, StatusCode};
use std::sync::Arc;

pub(crate) fn router(state: Arc<SiteMountState>) -> Router {
    Router::new().fallback(serve).with_state(state)
}

async fn serve(
    State(state): State<Arc<SiteMountState>>,
    request: Request,
) -> Result<Response, AppErr> {
    let method = request.method().clone();
    if method != Method::GET && method != Method::HEAD {
        let mut response =
            AppErr::new(StatusCode::METHOD_NOT_ALLOWED, "method not allowed").into_response();
        response
            .headers_mut()
            .insert(ALLOW, HeaderValue::from_static("GET, HEAD"));
        return Ok(response);
    }
    let headers = request.headers().clone();
    let raw_path = request.uri().path().to_owned();
    let request_host = request_host(&headers, request.uri());
    let resolved = request_host
        .as_deref()
        .and_then(|host| state.registry.resolve(host))
        .ok_or_else(AppErr::not_found)?;
    let (routed_host, artifact) = match resolved {
        Resolved::Live(host, artifact) => (host, artifact),
        Resolved::Gone => return Err(site_gone()),
    };
    let parsed = parse_path(&raw_path)?;
    let root = artifact.root_key();
    let manifest = load_manifest(&state, &root).await?;
    let hook_host = request_host.unwrap_or(routed_host);
    let Some(rel) = parsed
        .candidates()
        .into_iter()
        .find(|rel| manifest.contains(rel))
    else {
        return serve_not_found(
            &state, &root, &manifest, &method, &headers, &raw_path, &hook_host,
        )
        .await;
    };
    let expected = manifest
        .checksum(&rel)
        .expect("a candidate is listed in the manifest");
    let bytes = load_verified_bytes(&state, &root, &rel, expected).await?;
    let bytes = maybe_render_html(&state, &rel, bytes, &hook_host, &raw_path, &headers).await?;
    Ok(respond_static(
        &method,
        &headers,
        &rel,
        bytes,
        StatusCode::OK,
    ))
}

fn site_gone() -> AppErr {
    AppErr::new(StatusCode::GONE, "site is offline").with_code("site_mount_closed")
}

async fn serve_not_found(
    state: &SiteMountState,
    root: &str,
    manifest: &crate::site_mount::SiteMountManifest,
    method: &Method,
    headers: &HeaderMap,
    raw_path: &str,
    hook_host: &str,
) -> Result<Response, AppErr> {
    let Some(rel) = manifest.not_found_page() else {
        return Err(AppErr::not_found());
    };
    let expected = manifest
        .checksum(rel)
        .expect("404.html is listed in the manifest");
    let bytes = load_verified_bytes(state, root, rel, expected).await?;
    let bytes = maybe_render_html(state, rel, bytes, hook_host, raw_path, headers).await?;
    Ok(respond_static(
        method,
        headers,
        rel,
        bytes,
        StatusCode::NOT_FOUND,
    ))
}

fn is_html(rel: &str) -> bool {
    rel.rsplit_once('.').is_some_and(|(_, extension)| {
        extension.eq_ignore_ascii_case("html") || extension.eq_ignore_ascii_case("htm")
    })
}

async fn maybe_render_html(
    state: &SiteMountState,
    rel: &str,
    bytes: Bytes,
    host: &str,
    raw_path: &str,
    headers: &HeaderMap,
) -> Result<Bytes, AppErr> {
    if !is_html(rel) {
        return Ok(bytes);
    }
    let Some(hook) = &state.html_hook else {
        return Ok(bytes);
    };
    let html = String::from_utf8(bytes.to_vec()).map_err(|_| {
        AppErr::invariant(format!("site mount html artifact {rel} is not valid UTF-8"))
    })?;
    let rendered = hook
        .render(SiteMountHtmlRequest {
            host: host.to_owned(),
            path: raw_path.to_owned(),
            headers: headers.clone(),
            html,
        })
        .await?;
    Ok(Bytes::from(rendered))
}
