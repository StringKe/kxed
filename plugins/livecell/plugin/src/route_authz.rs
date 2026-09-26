//! navigate 与 remount 的目标路径授权：这两条路径由客户端指定路径，不再经过
//! HTTP router，AuthorizationPlugin 的 path rule 只覆盖 `/_livecell` 本身。
//! engine 把目标路径交回宿主，这里按与 authz layer 完全相同的语义重新裁决。

use kxed_core::plugin::AppState;
use kxed_livecell::LivecellRuntime;

#[cfg(feature = "authz")]
pub(super) fn install(runtime: &LivecellRuntime, state: &AppState) {
    use kxed_plugin_authz::AuthorizationService;
    let Some(service) = state.get::<AuthorizationService>() else {
        return;
    };
    runtime.navigation_authorizer(std::sync::Arc::new(RouteAuthorizer { service }));
}

/// 未编译 authz feature 的 binary 没有可用的裁决入口，保持 engine 的放行分支。
#[cfg(not(feature = "authz"))]
pub(super) fn install(_runtime: &LivecellRuntime, _state: &AppState) {}

#[cfg(feature = "authz")]
struct RouteAuthorizer {
    service: std::sync::Arc<kxed_plugin_authz::AuthorizationService>,
}

#[cfg(feature = "authz")]
impl kxed_livecell::NavigationAuthorizer for RouteAuthorizer {
    fn authorize<'a>(
        &'a self,
        request: kxed_livecell::NavigationAuthorizeRequest<'a>,
    ) -> kxed_livecell::NavigationDecisionFuture<'a> {
        Box::pin(self.decide(request.path, request.viewer))
    }
}

#[cfg(feature = "authz")]
impl RouteAuthorizer {
    /// 与 authz layer 逐条对齐：public path 放行、无 subject 拒绝、engine 报错拒绝。
    /// 目标路径是一次页面装载，动作按 GET 求值。
    async fn decide(
        &self,
        path: &str,
        viewer: &kxed_livecell::Viewer,
    ) -> kxed_livecell::NavigationDecision {
        use kxed_livecell::NavigationDecision;
        if self.service.is_public_path(path) {
            return NavigationDecision::Allow;
        }
        let Some(subject) = viewer.subject() else {
            return NavigationDecision::Deny;
        };
        let guard = self.service.default_guard().clone();
        let Some(identity) = identity_of(guard, subject, viewer.tenant()) else {
            return NavigationDecision::Deny;
        };
        match self.service.authorize(&identity, path, "GET").await {
            Ok(true) => NavigationDecision::Allow,
            _ => NavigationDecision::Deny,
        }
    }
}

/// Viewer 只带 subject 与 tenant，按 authz 的默认 guard 裁决；scheme 不参与裁决，用固定标记补齐。
#[cfg(feature = "authz")]
fn identity_of(
    guard: kxed_core::GuardName,
    subject: &str,
    tenant: Option<&str>,
) -> Option<kxed_core::Identity> {
    let identity = kxed_core::Identity::new(guard, subject, "livecell").ok()?;
    match tenant {
        Some(tenant) => identity.with_tenant(tenant).ok(),
        None => Some(identity),
    }
}
