//! 在首屏、WebSocket 复验与跨节点转发入口为 `Viewer` 填充最新已验签角色与权限快照。

use kxed_core::access::GuardAccessRegistry;
use kxed_core::plugin::AppState;
use kxed_core::{AppCtx, AppErr, Identity};
use kxed_livecell::Viewer;

/// 从 `AppCtx` 构造 `Viewer` 并立即填充最新已验签角色与权限快照。
pub(crate) async fn ctx_enriched_viewer(
    ctx: &AppCtx,
    guard: Option<&str>,
) -> Result<Viewer, AppErr> {
    let viewer = super::ctx_viewer(ctx, guard)?;
    let identity = ctx.request_context().and_then(|req| match guard {
        Some(g) => req.identity_of(g),
        None => req.identity(),
    });
    Ok(enrich_viewer(&ctx.app_state(), viewer, identity.as_deref()).await)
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
    } else if let Ok(Some(resolved_id)) = super::viewer_identity::resolve(state, &viewer, None).await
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
        if let Ok(resolved) = spoke.resolve(&mesh, subject, tenant).await {
            if let Some(role) = resolved.role {
                grants = grants.with_role(role);
            }
            let is_super = resolved.is_super_admin || grants.is_super_admin();
            grants = grants
                .with_permissions(resolved.permissions)
                .with_super_admin(is_super);
        }
    }

    viewer.with_grants(grants)
}
