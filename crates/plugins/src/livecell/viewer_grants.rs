//! 在首屏、WebSocket 复验与跨节点转发入口为 `Viewer` 注入请求来源与统一 `core::auth` 句柄。

use axum::http::header::HOST;
use axum::http::HeaderMap;
use kxed_core::auth::{AuthContext, Authorizer, PrincipalUid};
use kxed_core::plugin::AppState;
use kxed_core::{AppCtx, AppErr, Identity};
use kxed_livecell::Viewer;
use std::net::Ipv6Addr;
use std::sync::Arc;

/// 从 `AppCtx` 构造 `Viewer`，注入请求主机/协议元信息、强类型 `PrincipalUid`、`AuthContext` 与 `Authorizer`。
pub(crate) async fn ctx_enriched_viewer(
    ctx: &AppCtx,
    guard: Option<&str>,
    headers: &HeaderMap,
) -> Result<Viewer, AppErr> {
    let mut viewer = with_request_origin(super::ctx_viewer(ctx, guard)?, headers);
    let req_ctx = ctx.request_context();
    if let Some(principal) = req_ctx.and_then(|req| req.principal()) {
        viewer = viewer.with_principal(principal);
    }
    let identity = req_ctx.and_then(|req| match guard {
        Some(g) => req.identity_of(g),
        None => req.identity(),
    });
    Ok(enrich_viewer(&ctx.app_state(), viewer, identity.as_deref()).await)
}

/// 将当前 HTTP 请求的合法无端口 `Host` 与协议注入 `Viewer` 元信息（供多 Host `{host}` 链接展开）。
pub(crate) fn with_request_origin(mut viewer: Viewer, headers: &HeaderMap) -> Viewer {
    if let Some(host) = parse_request_host(headers) {
        viewer = viewer.with_request_host(host);
    }
    let scheme = match headers
        .get("x-forwarded-proto")
        .and_then(|value| value.to_str().ok())
        .map(str::trim)
    {
        Some("https") => "https",
        _ => "http",
    };
    viewer.with_request_scheme(scheme)
}

fn parse_request_host(headers: &HeaderMap) -> Option<&str> {
    let raw = headers
        .get(HOST)
        .and_then(|value| value.to_str().ok())
        .map(str::trim)?;
    if raw.is_empty()
        || raw.bytes().any(|b| {
            b.is_ascii_control()
                || matches!(b, b' ' | b'/' | b'@' | b'?' | b'#' | b'\\' | b'{' | b'}')
        })
    {
        return None;
    }
    if let Some(bracketed) = raw.strip_prefix('[') {
        let (inner, rest) = bracketed.split_once(']')?;
        inner.parse::<Ipv6Addr>().ok()?;
        if !rest.is_empty() {
            rest.strip_prefix(':')?.parse::<u16>().ok()?;
        }
        return Some(inner);
    }
    let (host, port) = match raw.split_once(':') {
        Some((host, port)) => (host, Some(port)),
        None => (raw, None),
    };
    if let Some(port) = port {
        port.parse::<u16>().ok()?;
    }
    if host.is_empty()
        || host.starts_with('.')
        || host.ends_with('.')
        || !host
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'.')
    {
        return None;
    }
    Some(host)
}

/// 为已认证 `Viewer` 挂载 `PrincipalUid`、`AuthContext` 与 `AppState` 中的统一 `Authorizer`。
pub(crate) async fn enrich_viewer(
    state: &AppState,
    mut viewer: Viewer,
    identity: Option<&Identity>,
) -> Viewer {
    if !viewer.is_authenticated() {
        return viewer;
    }

    if let Some(authorizer) = state.get::<Arc<dyn Authorizer>>() {
        viewer = viewer.with_authorizer(Arc::clone(&authorizer));
    }

    if let Some(identity) = identity {
        if viewer.principal().is_none() {
            if let Ok(uid) = PrincipalUid::new(identity.guard().as_str(), identity.subject()) {
                viewer = viewer.with_principal(uid);
            }
        }
        viewer = viewer.with_auth_context(AuthContext::from_identity(identity));
    } else if viewer.principal().is_none() {
        if let (Some(guard), Some(subject)) = (viewer.guard(), viewer.subject()) {
            if let Ok(uid) = PrincipalUid::new(guard, subject) {
                viewer = viewer.with_principal(uid);
            }
        }
        let mut auth_ctx = viewer.auth_context().clone();
        if auth_ctx.tenant.is_none() {
            auth_ctx.tenant = viewer.tenant().map(str::to_owned);
        }
        viewer = viewer.with_auth_context(auth_ctx);
    }

    viewer
}
