//! 在首屏、WebSocket 复验与跨节点转发入口为 `Viewer` 注入请求来源与统一 `core::auth` 句柄。

use axum::http::header::HOST;
use axum::http::HeaderMap;
use kxed_core::auth::{AuthContext, Authorizer, PrincipalUid};
use kxed_core::plugin::AppState;
use kxed_core::{AppCtx, AppErr, Identity};
use kxed_livecell::Viewer;
use std::net::Ipv6Addr;
use std::sync::Arc;

/// 异步版 `ctx_viewer`：补齐 `PrincipalUid`、`AuthContext`、`Authorizer` 与 `EntityStore` 中的授权岗位/用户组。
pub(crate) async fn ctx_viewer_async(
    ctx: &AppCtx,
    guard: Option<&str>,
) -> Result<Viewer, AppErr> {
    let viewer = super::ctx_viewer(ctx, guard)?;
    Ok(with_entity_store_roles(&ctx.app_state(), viewer).await)
}

/// 从 `AppCtx` 构造 `Viewer`，注入请求主机/协议元信息、强类型 `PrincipalUid`、`AuthContext`、`Authorizer` 与授权岗位/用户组。
pub(crate) async fn ctx_enriched_viewer(
    ctx: &AppCtx,
    guard: Option<&str>,
    headers: &HeaderMap,
) -> Result<Viewer, AppErr> {
    Ok(with_request_origin(
        ctx_viewer_async(ctx, guard).await?,
        headers,
    ))
}

/// 为已认证 `Viewer` 注入当前会话的 CSRF 令牌（供顶栏「退出登录」一键 POST 表单提交）；匿名访问不触碰会话。
pub(crate) async fn attach_session_csrf(
    viewer: Viewer,
    extensions: &axum::http::Extensions,
) -> Viewer {
    #[cfg(feature = "session")]
    if viewer.is_authenticated() {
        if let Ok(session) = crate::session::Session::from_extensions(extensions) {
            if let Ok(token) = crate::session::csrf_token(&session).await {
                return viewer.with_csrf_token(token);
            }
        }
    }
    let _ = extensions;
    viewer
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

/// 从 `AppState` 解析指定 `guard` 的已配置 Cedar `principal_type`（优先 `FlyAccounts`，其次 `AuthGuards` 的 `auth.principal_type`）。
pub(crate) fn configured_principal_type(state: &AppState, guard: Option<&str>) -> Option<String> {
    #[cfg(feature = "livecell-fly")]
    if let Some(accounts) = state.get::<crate::livecell::fly::FlyAccounts>() {
        if let Some(pt) = accounts.resolved_principal_type(guard) {
            return Some(pt);
        }
    }
    #[cfg(any(feature = "livecell-auth", all(feature = "livecell", feature = "auth")))]
    if let Some(guards) = state.get::<crate::auth::AuthGuards>() {
        if let Some(pt) = guards.principal_type() {
            return Some(pt.to_owned());
        }
    }
    let _ = (state, guard);
    None
}

/// 同步为已认证 `Viewer` 补齐 `PrincipalUid`、`AuthContext` 与 `AppState` 中的统一 `Authorizer`（不覆盖已有请求级覆写）。
pub(crate) fn enrich_viewer_sync(
    state: &AppState,
    viewer: Viewer,
    identity: Option<&Identity>,
) -> Viewer {
    let fallback = state.get::<Arc<dyn Authorizer>>().map(|a| Arc::clone(&*a));
    let guard = identity
        .map(|id| id.guard().as_str())
        .or_else(|| viewer.guard());
    let principal_type = configured_principal_type(state, guard);
    let viewer = with_stateless_sso_roles(state, viewer);
    enrich_viewer_with(viewer, identity, fallback, principal_type.as_deref())
}

/// 无状态 SSO 访客的成员角色只在验签后的 claims 缓存里；缓存未命中的访客在 procedure 入口同样按未验证拒绝，不会带着 `None` 进写方法。
#[cfg(feature = "livecell-fly")]
fn with_stateless_sso_roles(state: &AppState, viewer: Viewer) -> Viewer {
    if viewer.roles().is_some() || viewer.auth_session().is_some() {
        return viewer;
    }
    let claims = state
        .get::<crate::livecell::fly::FlyAccounts>()
        .and_then(|accounts| accounts.stateless_claims(&viewer));
    match claims {
        Some(claims) => viewer.with_roles(claims.roles),
        None => viewer,
    }
}

#[cfg(not(feature = "livecell-fly"))]
fn with_stateless_sso_roles(_state: &AppState, viewer: Viewer) -> Viewer {
    viewer
}

/// 为已认证 `Viewer` 补齐 `PrincipalUid`、`AuthContext`、`Authorizer` 及授权实体存储中的岗位与用户组元信息。
pub(crate) async fn enrich_viewer(
    state: &AppState,
    viewer: Viewer,
    identity: Option<&Identity>,
) -> Viewer {
    let viewer = enrich_viewer_sync(state, viewer, identity);
    with_entity_store_roles(state, viewer).await
}

#[cfg(any(feature = "livecell-auth", all(feature = "livecell", feature = "auth")))]
async fn with_entity_store_roles(state: &AppState, mut viewer: Viewer) -> Viewer {
    use kxed_core::auth::EntityUid;
    use std::collections::{BTreeSet, VecDeque};
    use std::time::UNIX_EPOCH;

    if !viewer.is_authenticated() {
        return viewer;
    }
    if viewer.app_roles().is_some() && viewer.groups().is_some() {
        return viewer;
    }
    let Some(store) = state.get::<Arc<dyn crate::auth::EntityStore>>() else {
        return fill_app_roles_from_session_roles(viewer);
    };
    let Some(principal) = viewer.principal() else {
        return fill_app_roles_from_session_roles(viewer);
    };
    let Ok(root) = EntityUid::new(principal.entity_type(), principal.id()) else {
        return fill_app_roles_from_session_roles(viewer);
    };
    let now_us = kxed_core::clock::now()
        .duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|d| i64::try_from(d.as_micros()).ok())
        .unwrap_or(0);
    let mut visited = BTreeSet::new();
    let mut queue = VecDeque::new();
    visited.insert(root.clone());
    queue.push_back((root, 0usize));
    let mut app_roles = BTreeSet::new();
    let mut groups = BTreeSet::new();
    const MAX_DEPTH: usize = 4;
    while let Some((child, depth)) = queue.pop_front() {
        if depth >= MAX_DEPTH {
            continue;
        }
        let Ok(edges) = store.list_edges_by_child(&child, now_us).await else {
            return fill_app_roles_from_session_roles(viewer);
        };
        for edge in edges {
            let parent = edge.parent;
            match parent.entity_type() {
                "AppRole" | "Role" => {
                    app_roles.insert(parent.id().to_owned());
                }
                "Group" => {
                    groups.insert(parent.id().to_owned());
                }
                _ => {}
            }
            if visited.insert(parent.clone()) {
                queue.push_back((parent, depth + 1));
            }
        }
    }
    if viewer.app_roles().is_none() {
        viewer = viewer.with_app_roles(app_roles);
    }
    if viewer.groups().is_none() {
        viewer = viewer.with_groups(groups);
    }
    viewer
}

#[cfg(not(any(feature = "livecell-auth", all(feature = "livecell", feature = "auth"))))]
async fn with_entity_store_roles(_state: &AppState, viewer: Viewer) -> Viewer {
    fill_app_roles_from_session_roles(viewer)
}

fn fill_app_roles_from_session_roles(viewer: Viewer) -> Viewer {
    if viewer.app_roles().is_some() {
        return viewer;
    }
    let Some(roles) = viewer.roles() else {
        return viewer;
    };
    let extracted: Vec<String> = roles
        .iter()
        .filter_map(|raw| {
            let trimmed = raw.trim();
            let (ty, rest) = trimmed.rsplit_once("::")?;
            if ty != "AppRole" && ty != "Role" {
                return None;
            }
            let id = rest
                .strip_prefix('"')
                .and_then(|s| s.strip_suffix('"'))
                .unwrap_or(rest);
            (!id.is_empty()).then(|| id.to_owned())
        })
        .collect();
    if extracted.is_empty() {
        return viewer;
    }
    viewer.with_app_roles(extracted)
}

/// 统一的 `Viewer` 安全上下文富化入口（Livecell 页面、WS、转发入站与 `FlyAccounts` 共用）：
/// 不覆盖已挂载的请求级 `Authorizer` 或 `AuthContext` 字段，仅补齐缺省项并按需覆盖强类型 `principal_type`。
pub(crate) fn enrich_viewer_with(
    mut viewer: Viewer,
    identity: Option<&Identity>,
    fallback_authorizer: Option<Arc<dyn Authorizer>>,
    configured_principal_type: Option<&str>,
) -> Viewer {
    if !viewer.is_authenticated() {
        return viewer;
    }

    if viewer.authorizer().is_none() {
        if let Some(authorizer) = fallback_authorizer {
            viewer = viewer.with_authorizer(authorizer);
        }
    }

    let mut auth_ctx = viewer.auth_context();
    if let Some(identity) = identity {
        if configured_principal_type.is_some() || viewer.principal().is_none() {
            let entity_type = configured_principal_type.unwrap_or(identity.guard().as_str());
            if let Ok(uid) = PrincipalUid::new(entity_type, identity.subject()) {
                viewer = viewer.with_principal(uid);
            }
        }
        auth_ctx.fill_missing_from(AuthContext::from_identity(identity));
    } else if configured_principal_type.is_some() || viewer.principal().is_none() {
        if let (Some(guard), Some(subject)) = (viewer.guard(), viewer.subject()) {
            let entity_type = configured_principal_type.unwrap_or(guard);
            if let Ok(uid) = PrincipalUid::new(entity_type, subject) {
                viewer = viewer.with_principal(uid);
            }
        }
    }
    if auth_ctx.tenant.is_none() {
        auth_ctx.tenant = viewer.tenant().map(str::to_owned);
    }
    viewer.with_auth_context(auth_ctx)
}
