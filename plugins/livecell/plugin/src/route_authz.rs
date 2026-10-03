//! navigate、remount 与已打开页面上命令的路径裁决：这些路径不再经过 HTTP router，
//! AuthPlugin 与 AuthorizationPlugin 的路径规则只覆盖 `/_livecell` 本身。engine 把
//! 页面路径交回宿主，这里按 HTTP 首屏相同的语义重新裁决，命令与导航用同一裁决。

use kxed_core::plugin::AppState;
use kxed_livecell::{
    LivecellRuntime, NavigationAuthorizeRequest, NavigationAuthorizer, NavigationDecision,
    NavigationDecisionFuture, Viewer,
};
use std::sync::Arc;

pub(super) fn install(runtime: &LivecellRuntime, state: &AppState) {
    let authorizer = RouteAuthorizer {
        #[cfg(feature = "auth")]
        guards: state.get::<kxed_plugin_auth::AuthGuards>(),
        #[cfg(feature = "authz")]
        service: state.get::<kxed_plugin_authz::AuthorizationService>(),
        #[cfg(feature = "authz")]
        warnings: Default::default(),
    };
    let _ = state;
    if authorizer.is_active() {
        runtime.navigation_authorizer(Arc::new(authorizer));
    }
}

struct RouteAuthorizer {
    #[cfg(feature = "auth")]
    guards: Option<Arc<kxed_plugin_auth::AuthGuards>>,
    #[cfg(feature = "authz")]
    service: Option<Arc<kxed_plugin_authz::AuthorizationService>>,
    /// 授权后端故障时每个导航都会失败，告警按窗口合并，逐次计数在 engine 的 stats。
    #[cfg(feature = "authz")]
    warnings: kxed_livecell::WarnWindow,
}

impl NavigationAuthorizer for RouteAuthorizer {
    fn authorize<'a>(
        &'a self,
        request: NavigationAuthorizeRequest<'a>,
    ) -> NavigationDecisionFuture<'a> {
        Box::pin(self.decide(request.path, request.viewer))
    }
}

impl RouteAuthorizer {
    fn is_active(&self) -> bool {
        #[cfg(feature = "auth")]
        if self.guards.is_some() {
            return true;
        }
        #[cfg(feature = "authz")]
        if self.service.is_some() {
            return true;
        }
        false
    }

    /// 目标路径属于另一个 guard，或按 `auth.required_paths` 要求登录而 viewer 匿名时整页加载，
    /// 由首屏按目标路径取身份或回 401；无法唯一解码的路径在 HTTP layer 是 400，这里拒绝。
    /// 同一 guard 内再与 authz layer 逐条对齐。
    async fn decide(&self, path: &str, viewer: &Viewer) -> NavigationDecision {
        #[cfg(feature = "auth")]
        if let Some(guards) = &self.guards {
            let Some(target) = guards.guard_for_path(path) else {
                return NavigationDecision::Deny;
            };
            if viewer.guard() != Some(target.as_str()) {
                return NavigationDecision::Reload;
            }
            if guards.requires_identity(path) == Some(true) && viewer.subject().is_none() {
                return NavigationDecision::Reload;
            }
        }
        #[cfg(feature = "authz")]
        if let Some(service) = &self.service {
            return authorize(service, &self.warnings, path, viewer).await;
        }
        let _ = (path, viewer);
        NavigationDecision::Allow
    }
}

/// 目标路径是一次页面装载，动作按 GET 求值；viewer 没有 guard 时按 authz 的默认 guard 裁决。
#[cfg(feature = "authz")]
async fn authorize(
    service: &kxed_plugin_authz::AuthorizationService,
    warnings: &kxed_livecell::WarnWindow,
    path: &str,
    viewer: &Viewer,
) -> NavigationDecision {
    if service.is_public_path(path) {
        return NavigationDecision::Allow;
    }
    let Some(subject) = viewer.subject() else {
        return NavigationDecision::Deny;
    };
    let guard = match viewer.guard() {
        Some(guard) => kxed_core::GuardName::new(guard).ok(),
        None => Some(service.default_guard().clone()),
    };
    let Some(identity) = guard.and_then(|guard| identity_of(guard, subject, viewer)) else {
        return NavigationDecision::Deny;
    };
    match service.authorize(&identity, path, "GET").await {
        Ok(true) => NavigationDecision::Allow,
        Ok(false) => NavigationDecision::Deny,
        // 后端故障不是拒绝：回可重试的 Unavailable，永久 403 会让浏览器停止重试并提示刷新。
        Err(error) => {
            if let Some(suppressed) = warnings.admit() {
                tracing::warn!(target: "kxed::livecell", %path, error = ?error, suppressed, "livecell navigation authorization unavailable");
            }
            NavigationDecision::Unavailable
        }
    }
}

/// scheme 不参与裁决，用固定标记补齐；带上认证记录 ID，受限 token 的 abilities 上限因此同样生效。
#[cfg(feature = "authz")]
fn identity_of(
    guard: kxed_core::GuardName,
    subject: &str,
    viewer: &Viewer,
) -> Option<kxed_core::Identity> {
    let mut identity = kxed_core::Identity::new(guard, subject, "livecell").ok()?;
    if let Some(tenant) = viewer.tenant() {
        identity = identity.with_tenant(tenant).ok()?;
    }
    if let Some(session) = viewer.auth_session() {
        identity = identity.with_auth_session(session).ok()?;
    }
    Some(identity)
}
