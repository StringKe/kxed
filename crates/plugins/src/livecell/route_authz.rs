//! navigate、remount 与已打开页面上命令的路径裁决：这些路径不经过 HTTP router，AuthPlugin 与 AuthorizationPlugin 的路径规则只覆盖 `/_livecell` 本身。
//! engine 把页面路径交回宿主，这里按与 HTTP 首屏相同的语义重新裁决，命令与导航共用同一裁决。

use kxed_core::plugin::AppState;
use kxed_livecell::{
    LivecellRuntime, NavigationAuthorizeRequest, NavigationAuthorizer, NavigationDecision, Viewer,
};
#[cfg(any(
    any(feature = "livecell-auth", all(feature = "livecell", feature = "auth")),
    any(
        feature = "livecell-authz",
        all(feature = "livecell", feature = "authz")
    )
))]
use std::sync::Arc;

pub(super) fn install(runtime: &LivecellRuntime, state: &AppState) {
    let authorizer = RouteAuthorizer {
        #[cfg(any(feature = "livecell-auth", all(feature = "livecell", feature = "auth")))]
        guards: state.get::<crate::auth::AuthGuards>(),
        #[cfg(any(
            feature = "livecell-authz",
            all(feature = "livecell", feature = "authz")
        ))]
        service: state.get::<crate::authz::AuthorizationService>(),
        #[cfg(any(
            feature = "livecell-authz",
            all(feature = "livecell", feature = "authz")
        ))]
        warnings: Default::default(),
        #[cfg(any(
            feature = "livecell-authz",
            all(feature = "livecell", feature = "authz")
        ))]
        state: state.clone(),
    };
    let _ = state;
    if authorizer.is_active() {
        runtime.set_navigation_authorizer(authorizer);
    }
}

struct RouteAuthorizer {
    #[cfg(any(feature = "livecell-auth", all(feature = "livecell", feature = "auth")))]
    guards: Option<Arc<crate::auth::AuthGuards>>,
    #[cfg(any(
        feature = "livecell-authz",
        all(feature = "livecell", feature = "authz")
    ))]
    service: Option<Arc<crate::authz::AuthorizationService>>,
    /// 授权后端故障时每个导航都会失败，告警按窗口合并，逐次计数在 engine 的 stats。
    #[cfg(any(
        feature = "livecell-authz",
        all(feature = "livecell", feature = "authz")
    ))]
    warnings: kxed_livecell::WarnWindow,
    #[cfg(any(
        feature = "livecell-authz",
        all(feature = "livecell", feature = "authz")
    ))]
    state: AppState,
}

impl NavigationAuthorizer for RouteAuthorizer {
    async fn authorize(&self, request: NavigationAuthorizeRequest<'_>) -> NavigationDecision {
        self.decide(request.path, request.viewer).await
    }
}

impl RouteAuthorizer {
    fn is_active(&self) -> bool {
        #[cfg(any(feature = "livecell-auth", all(feature = "livecell", feature = "auth")))]
        if self.guards.is_some() {
            return true;
        }
        #[cfg(any(
            feature = "livecell-authz",
            all(feature = "livecell", feature = "authz")
        ))]
        if self.service.is_some() {
            return true;
        }
        false
    }

    /// 目标路径属于另一个 guard，或按 `auth.required_paths` 要求登录而 viewer 匿名时整页加载，由首屏按目标路径取身份或回 401；无法唯一解码的路径在 HTTP layer 是 400，这里拒绝。
    /// 同一 guard 内再与 authz layer 逐条对齐。
    async fn decide(&self, path: &str, viewer: &Viewer) -> NavigationDecision {
        #[cfg(any(feature = "livecell-auth", all(feature = "livecell", feature = "auth")))]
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
        #[cfg(any(
            feature = "livecell-authz",
            all(feature = "livecell", feature = "authz")
        ))]
        if let Some(service) = &self.service {
            return authorize(service, &self.state, &self.warnings, path, viewer).await;
        }
        let _ = (path, viewer);
        NavigationDecision::Allow
    }
}

/// 目标路径是一次页面装载，动作按 GET 求值；viewer 没有 guard 时按 authz 的默认 guard 裁决。
#[cfg(any(
    feature = "livecell-authz",
    all(feature = "livecell", feature = "authz")
))]
async fn authorize(
    service: &crate::authz::AuthorizationService,
    state: &AppState,
    warnings: &kxed_livecell::WarnWindow,
    path: &str,
    viewer: &Viewer,
) -> NavigationDecision {
    if service.is_public_path(path) {
        return NavigationDecision::Allow;
    }
    let guard = match viewer.guard() {
        Some(guard) => kxed_core::GuardName::new(guard).ok(),
        None => Some(service.default_guard().clone()),
    };
    let Some(guard) = guard else {
        return NavigationDecision::Deny;
    };
    let identity = match crate::livecell::viewer_identity::resolve(state, viewer, Some(guard)).await
    {
        Ok(Some(identity)) => identity,
        Ok(None) => return NavigationDecision::Deny,
        Err(error) => return unavailable(warnings, path, &error),
    };
    match service.allows_path(&identity, path, "GET").await {
        Ok(true) => NavigationDecision::Allow,
        Ok(false) => NavigationDecision::Deny,
        Err(error) => unavailable(warnings, path, &error),
    }
}

/// 认证存储或授权后端故障不是拒绝：回可重试的 Unavailable，永久 403 会让浏览器停止重试并提示刷新。
#[cfg(any(
    feature = "livecell-authz",
    all(feature = "livecell", feature = "authz")
))]
fn unavailable(
    warnings: &kxed_livecell::WarnWindow,
    path: &str,
    error: &dyn std::fmt::Debug,
) -> NavigationDecision {
    if let Some(suppressed) = warnings.admit() {
        tracing::warn!(target: "kxed::livecell", %path, error = ?error, suppressed, "livecell navigation authorization unavailable");
    }
    NavigationDecision::Unavailable
}
