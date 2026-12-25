//! navigate、remount 与已打开页面上命令的路径裁决：这些路径不经过 HTTP router，
//! `AuthPlugin` 的路径规则只覆盖 `/_livecell` 本身。
//! engine 把页面路径交回宿主，这里按与 HTTP 首屏相同的语义重新裁决。

use kxed_core::plugin::AppState;
use kxed_livecell::{
    LivecellRuntime, NavigationAuthorizeRequest, NavigationAuthorizer, NavigationDecision, Viewer,
};
#[cfg(any(feature = "livecell-auth", all(feature = "livecell", feature = "auth")))]
use std::sync::Arc;

pub(super) fn install(runtime: &LivecellRuntime, state: &AppState) {
    let authorizer = RouteAuthorizer {
        #[cfg(any(feature = "livecell-auth", all(feature = "livecell", feature = "auth")))]
        guards: state.get::<crate::auth::AuthGuards>(),
    };
    let _ = state;
    if authorizer.is_active() {
        runtime.set_navigation_authorizer(authorizer);
    }
}

struct RouteAuthorizer {
    #[cfg(any(feature = "livecell-auth", all(feature = "livecell", feature = "auth")))]
    guards: Option<Arc<crate::auth::AuthGuards>>,
}

impl NavigationAuthorizer for RouteAuthorizer {
    async fn authorize(&self, request: NavigationAuthorizeRequest<'_>) -> NavigationDecision {
        self.decide(request.path, request.viewer).await
    }
}

impl RouteAuthorizer {
    fn is_active(&self) -> bool {
        #[cfg(any(feature = "livecell-auth", all(feature = "livecell", feature = "auth")))]
        {
            self.guards.is_some()
        }
        #[cfg(not(any(feature = "livecell-auth", all(feature = "livecell", feature = "auth"))))]
        {
            false
        }
    }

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
        let _ = (path, viewer);
        NavigationDecision::Allow
    }
}
