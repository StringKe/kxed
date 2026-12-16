//! 页面之外的入口（JSON handler、导入接口）拿可信 `Viewer` 的唯一写法：与 Livecell 首屏同一条规则，避免应用从 `Identity` 逐项拼装 guard、subject、tenant 与认证记录。

use crate::livecell::page_guard;
use crate::livecell::viewer_grants::ctx_viewer_async;
use axum::extract::{FromRequestParts, OriginalUri};
use axum::http::request::Parts;
use kxed_core::{AppCtx, AppErr};
use kxed_livecell::Viewer;
use std::ops::Deref;

/// handler 参数：按页面同一规则给出的可信 viewer，`&viewer` 直接传给要 `&Viewer` 的 service 与 `ResourceError::validate_localized`。
/// 路径所属 guard 由 `auth.guard_paths` 决定，这个 guard 下没有身份时是带 guard 的匿名 viewer；没有 AuthPlugin 时取请求的 primary 身份。
/// 认证存储不可用时 503 `authentication_unavailable`，路径无法唯一解码时 400 `invalid_request_path`。
#[derive(Clone)]
pub struct RequestViewer(Viewer);

impl RequestViewer {
    pub fn viewer(&self) -> &Viewer {
        &self.0
    }

    pub fn into_viewer(self) -> Viewer {
        self.0
    }
}

impl Deref for RequestViewer {
    type Target = Viewer;

    fn deref(&self) -> &Viewer {
        &self.0
    }
}

impl<S: Send + Sync> FromRequestParts<S> for RequestViewer {
    type Rejection = AppErr;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, Self::Rejection> {
        let ctx = AppCtx::from_request_parts(parts, state).await?;
        let path = match parts.extensions.get::<OriginalUri>() {
            Some(OriginalUri(uri)) => uri.path(),
            None => parts.uri.path(),
        };
        let guard = page_guard(&ctx.app_state(), path).map_err(|status| {
            AppErr::new(status, "ambiguous request path").with_code("invalid_request_path")
        })?;
        ctx_viewer_async(&ctx, guard.as_deref()).await.map(Self)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::{Request, StatusCode};
    use kxed_core::plugin::AppState;
    use kxed_core::{GuardName, Identity, IdentitySet, RequestContext};
    use std::sync::Arc;

    async fn extract(context: RequestContext) -> Result<RequestViewer, AppErr> {
        let mut parts = Request::new(()).into_parts().0;
        parts.extensions.insert(context);
        RequestViewer::from_request_parts(&mut parts, &()).await
    }

    fn context() -> RequestContext {
        RequestContext::new("request", AppState::default())
    }

    /// 与页面同一结论：guard、subject、租户与认证记录都来自请求身份，没有身份时是匿名 viewer。
    #[tokio::test]
    async fn the_viewer_carries_the_request_identity_like_a_page() {
        let anonymous = extract(context()).await.unwrap();
        assert!(!anonymous.is_authenticated());
        assert_eq!(anonymous.request_id(), Some("request"));
        let identity = Identity::new(GuardName::new("user").unwrap(), "alice", "test")
            .and_then(|identity| identity.with_tenant("acme"))
            .and_then(|identity| identity.with_auth_session("session-1"))
            .unwrap();
        let signed_in = context();
        signed_in.set_identity(Arc::new(identity)).unwrap();
        let viewer = extract(signed_in).await.unwrap().into_viewer();
        assert_eq!(viewer.guard(), Some("user"));
        assert_eq!(viewer.subject(), Some("alice"));
        assert_eq!(viewer.tenant(), Some("acme"));
        assert_eq!(viewer.auth_session(), Some("session-1"));
    }

    #[tokio::test]
    async fn an_unavailable_identity_store_is_503_not_an_anonymous_viewer() {
        let context = context();
        let user = GuardName::new("user").unwrap();
        let mut identities = IdentitySet::new(Some(user.clone()));
        identities.mark_unavailable(user);
        context.set_identities(identities).unwrap();
        let error = extract(context).await.err().expect("rejected");
        assert_eq!(error.status(), StatusCode::SERVICE_UNAVAILABLE);
    }

    #[tokio::test]
    async fn viewer_for_request_preserves_principal_auth_context_and_request_authorizer() {
        struct StubAuthorizer;
        impl kxed_core::auth::Authorizer for StubAuthorizer {
            fn inspect<'a>(
                &'a self,
                _request: &'a kxed_core::auth::AuthzRequest,
            ) -> kxed_core::auth::BoxFuture<
                'a,
                Result<kxed_core::auth::AuthzDecision, kxed_core::auth::AuthzError>,
            > {
                Box::pin(async {
                    Ok(kxed_core::auth::AuthzDecision::allow(
                        vec!["req-override".into()],
                        0,
                    ))
                })
            }
            fn plan_filter<'a>(
                &'a self,
                _request: &'a kxed_core::auth::FilterRequest,
            ) -> kxed_core::auth::BoxFuture<
                'a,
                Result<kxed_core::auth::FilterPlan, kxed_core::auth::AuthzError>,
            > {
                Box::pin(async { Ok(kxed_core::auth::FilterPlan::AllowAll) })
            }
        }

        let signed_in = context();
        let identity = Identity::new(GuardName::new("user").unwrap(), "aping", "session").unwrap();
        let principal = kxed_core::auth::PrincipalUid::new("Employee", "aping").unwrap();
        let auth = kxed_core::auth::AuthContext::new()
            .with_tenant("acme")
            .with_metadata("department", kxed_core::auth::AttrValue::from("ops"));
        let authorizer: Arc<dyn kxed_core::auth::Authorizer> = Arc::new(StubAuthorizer);
        signed_in.set_identity(Arc::new(identity)).unwrap();
        signed_in.set_principal(principal.clone()).unwrap();
        signed_in.set_auth_context(auth).unwrap();
        signed_in.set_authorizer(Arc::clone(&authorizer)).unwrap();

        let viewer = extract(signed_in).await.unwrap().into_viewer();
        assert_eq!(viewer.principal(), Some(principal));
        assert_eq!(viewer.auth_context().tenant.as_deref(), Some("acme"));
        assert_eq!(
            viewer.auth_context().metadata.get("department"),
            Some(&kxed_core::auth::AttrValue::from("ops"))
        );
        assert!(Arc::ptr_eq(
            viewer.authorizer().expect("authorizer"),
            &authorizer
        ));
    }

    #[test]
    fn viewer_for_request_does_not_inherit_primary_principal_across_different_guard_same_subject() {
        let req = context();
        let admin_guard = GuardName::new("admin").unwrap();
        let user_guard = GuardName::new("user").unwrap();
        let admin_id = Arc::new(Identity::new(admin_guard.clone(), "1", "session").unwrap());
        let user_id = Arc::new(Identity::new(user_guard, "1", "session").unwrap());
        let mut identities = IdentitySet::new(Some(admin_guard));
        identities.insert(admin_id).unwrap();
        identities.insert(Arc::clone(&user_id)).unwrap();
        req.set_identities(identities).unwrap();
        req.set_principal(kxed_core::auth::PrincipalUid::new("Admin", "1").unwrap())
            .unwrap();
        req.set_auth_context(kxed_core::auth::AuthContext::new().with_tenant("hq"))
            .unwrap();

        let user_viewer =
            crate::livecell::assembly::viewer_for_request(Some(&req), Some(user_id.as_ref()));
        assert_eq!(user_viewer.guard(), Some("user"));
        assert_eq!(user_viewer.subject(), Some("1"));
        assert_eq!(
            user_viewer.principal(),
            Some(kxed_core::auth::PrincipalUid::new("user", "1").unwrap()),
            "secondary guard with same numeric subject must never inherit primary Admin principal"
        );
        assert!(user_viewer.auth_context().tenant.is_none());
    }
}
