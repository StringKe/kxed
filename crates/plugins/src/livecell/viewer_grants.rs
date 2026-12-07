//! 在首屏、WebSocket 复验与跨节点转发入口为 `Viewer` 填充最新已验签角色与权限快照。

use axum::http::header::HOST;
use axum::http::HeaderMap;
use kxed_core::access::GuardAccessRegistry;
use kxed_core::plugin::AppState;
use kxed_core::{AppCtx, AppErr, Identity};
use kxed_livecell::Viewer;
use std::net::Ipv6Addr;

/// 从 `AppCtx` 构造 `Viewer`，注入请求主机/协议元信息并立即填充最新已验签角色与权限快照。
pub(crate) async fn ctx_enriched_viewer(
    ctx: &AppCtx,
    guard: Option<&str>,
    headers: &HeaderMap,
) -> Result<Viewer, AppErr> {
    let viewer = with_request_origin(super::ctx_viewer(ctx, guard)?, headers);
    let identity = ctx.request_context().and_then(|req| match guard {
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

/// 按当前运行时已注册的授权源（`GuardAccessRegistry`、`StatelessSsoClaims`、`MeshIamSpoke`）
/// 为已认证 `Viewer` 刷新 `ViewerGrants`；匿名 viewer 原样返回。
pub(crate) async fn enrich_viewer(
    state: &AppState,
    viewer: Viewer,
    identity: Option<&Identity>,
) -> Viewer {
    if !viewer.is_authenticated() {
        return viewer;
    }
    let mut grants = viewer.grants().cloned().unwrap_or_default();

    if let Some(identity) = identity {
        if let Some(registry) = state.get::<GuardAccessRegistry>() {
            if let Ok(resolved) = registry.grants(identity).await {
                grants = grants
                    .with_roles(resolved.roles().map(str::to_owned))
                    .with_permissions(resolved.permissions().map(str::to_owned));
            }
        }
    } else if let Ok(Some(resolved_id)) =
        super::viewer_identity::resolve(state, &viewer, None).await
    {
        if let Some(registry) = state.get::<GuardAccessRegistry>() {
            if let Ok(resolved) = registry.grants(&resolved_id).await {
                grants = grants
                    .with_roles(resolved.roles().map(str::to_owned))
                    .with_permissions(resolved.permissions().map(str::to_owned));
            }
        }
    }

    #[cfg(feature = "livecell-fly")]
    if let Some(accounts) = state.get::<super::FlyAccounts>() {
        if let Some(claims) = accounts.stateless_claims(&viewer) {
            grants = grants.with_roles(claims.roles);
        }
    }

    #[cfg(feature = "mesh-iam")]
    if let (Some(spoke), Some(subject), Some(tenant)) = (
        state.get::<crate::mesh::iam::MeshIamSpoke>(),
        viewer.subject(),
        viewer.tenant(),
    ) {
        use crate::mesh::AppCtxMesh as _;
        let mesh = AppCtx::new(state.clone()).mesh();
        if let Ok(resolved) = spoke.resolve_in_tenant(&mesh, subject, tenant).await {
            let is_super = resolved.is_super_admin || grants.is_super_admin();
            grants = grants
                .with_roles(resolved.roles)
                .with_permissions(resolved.permissions)
                .with_super_admin(is_super);
        }
    }

    viewer.with_grants(grants)
}
