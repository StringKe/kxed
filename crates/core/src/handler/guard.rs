use crate::http::extract::FromRequestParts;
use crate::http::request::Parts;
use crate::http::response::{IntoResponse, Response};
use crate::{AppErr, Identity, RequestContext};
use std::marker::PhantomData;
use std::ops::Deref;
use std::sync::Arc;

/// 在类型上声明一套用户体系，供 `Authenticated<G>` 按 guard 取身份。
/// `NAME` 必须满足 `GuardName` 规则，否则提取器返回 500。
pub trait Guard: Send + Sync + 'static {
    const NAME: &'static str;
}

/// 要求请求已在 guard `G` 下认证，与路由的 primary guard 无关。
pub struct Authenticated<G: Guard> {
    identity: Arc<Identity>,
    guard: PhantomData<fn() -> G>,
}

impl<G: Guard> Authenticated<G> {
    pub fn identity(&self) -> &Arc<Identity> {
        &self.identity
    }

    pub fn into_inner(self) -> Arc<Identity> {
        self.identity
    }
}

impl<G: Guard> Deref for Authenticated<G> {
    type Target = Identity;

    fn deref(&self) -> &Identity {
        &self.identity
    }
}

impl<G: Guard> std::fmt::Debug for Authenticated<G> {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_tuple("Authenticated")
            .field(&self.identity)
            .finish()
    }
}

impl<G: Guard> Clone for Authenticated<G> {
    fn clone(&self) -> Self {
        Self {
            identity: self.identity.clone(),
            guard: PhantomData,
        }
    }
}

impl<G: Guard, S: Send + Sync> FromRequestParts<S> for Authenticated<G> {
    type Rejection = Response;

    async fn from_request_parts(parts: &mut Parts, _state: &S) -> Result<Self, Response> {
        let Some(context) = parts.extensions.get::<RequestContext>() else {
            return Err(AppErr::request_context_unavailable().into_response());
        };
        // 不合 GuardName 规则的名字永远不会有身份，返回 401 会把配置错误伪装成未登录。
        if let Err(error) = crate::request::validate_guard_name(G::NAME) {
            return Err(invalid_guard(G::NAME, error).into_response());
        }
        match context.identity_of(G::NAME) {
            Some(identity) => Ok(Self {
                identity,
                guard: PhantomData,
            }),
            None if context.is_identity_unavailable_of(G::NAME) => {
                Err(AppErr::authentication_unavailable().into_response())
            }
            None => Err(AppErr::unauthorized().into_response()),
        }
    }
}

fn invalid_guard(name: &str, error: impl std::fmt::Display) -> AppErr {
    AppErr::wiring(format_args!(
        "Guard::NAME {name:?} is not a valid guard name: {error}"
    ))
    .with_code("authentication_invalid_guard")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::http::StatusCode;
    use crate::http::header::{RETRY_AFTER, WWW_AUTHENTICATE};
    use crate::plugin::AppState;
    use crate::{AppErrCode, CallFailure, FailureClass, GuardName};

    struct Admin;

    impl Guard for Admin {
        const NAME: &'static str = "admin";
    }

    struct UppercaseAdmin;

    impl Guard for UppercaseAdmin {
        const NAME: &'static str = "Admin";
    }

    struct ReservedSystem;

    impl Guard for ReservedSystem {
        const NAME: &'static str = "system";
    }

    async fn extract(context: Option<RequestContext>) -> Result<String, (StatusCode, bool)> {
        extract_as::<Admin>(context).await
    }

    async fn extract_as<G: Guard>(
        context: Option<RequestContext>,
    ) -> Result<String, (StatusCode, bool)> {
        let mut request = ::http::Request::new(());
        if let Some(context) = context {
            request.extensions_mut().insert(context);
        }
        let (mut parts, ()) = request.into_parts();
        match Authenticated::<G>::from_request_parts(&mut parts, &()).await {
            Ok(admin) => Ok(admin.subject().to_owned()),
            Err(response) => Err((
                response.status(),
                response.headers().contains_key(WWW_AUTHENTICATE),
            )),
        }
    }

    #[tokio::test]
    async fn guard_extractor_reads_only_its_own_guard() {
        let context = RequestContext::new("request", AppState::default());
        let user = Identity::new(GuardName::new("user").unwrap(), "7", "test").unwrap();
        context.set_identity(Arc::new(user)).unwrap();
        assert_eq!(
            extract(Some(context)).await,
            Err((StatusCode::UNAUTHORIZED, true))
        );

        let context = RequestContext::new("request", AppState::default());
        let admin = Identity::new(GuardName::new("admin").unwrap(), "1", "test").unwrap();
        context.set_identity(Arc::new(admin)).unwrap();
        assert_eq!(extract(Some(context)).await.as_deref(), Ok("1"));

        assert_eq!(
            extract(None).await,
            Err((StatusCode::SERVICE_UNAVAILABLE, false))
        );
    }

    #[tokio::test]
    async fn unavailable_guard_answers_503_instead_of_unauthorized() {
        let context = RequestContext::new("request", AppState::default());
        let mut identities = crate::IdentitySet::new(Some(GuardName::new("user").unwrap()));
        identities.mark_unavailable(GuardName::new("admin").unwrap());
        context.set_identities(identities).unwrap();
        let mut request = ::http::Request::new(());
        request.extensions_mut().insert(context);
        let (mut parts, ()) = request.into_parts();
        let response = Authenticated::<Admin>::from_request_parts(&mut parts, &())
            .await
            .unwrap_err();
        assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
        assert_eq!(response.headers()[RETRY_AFTER], "1");
        assert!(!response.headers().contains_key(WWW_AUTHENTICATE));
        assert_eq!(code(&response), Some("authentication_unavailable"));
    }

    fn code(response: &Response) -> Option<&str> {
        response
            .extensions()
            .get::<AppErrCode>()
            .map(AppErrCode::as_str)
    }

    /// 提取器与 `ctx.grants()` 的 401 是同一个 `AppErr`：同样的 code、JSON 响应体与 challenge。
    #[tokio::test]
    async fn missing_identity_answers_the_same_401_as_grants() {
        let mut request = ::http::Request::new(());
        request
            .extensions_mut()
            .insert(RequestContext::new("request", AppState::default()));
        let (mut parts, ()) = request.into_parts();
        let extracted = Authenticated::<Admin>::from_request_parts(&mut parts, &())
            .await
            .unwrap_err();
        let expected = AppErr::unauthorized().into_response();
        assert_eq!(extracted.status(), StatusCode::UNAUTHORIZED);
        assert_eq!(code(&extracted), Some("unauthorized"));
        assert_eq!(extracted.headers(), expected.headers());
        assert_eq!(
            extracted.headers()[WWW_AUTHENTICATE],
            "Bearer realm=\"kxed\""
        );
        let body = crate::http::body::to_bytes(extracted.into_body(), 1024)
            .await
            .unwrap();
        assert_eq!(
            &body[..],
            br#"{"error":"unauthorized","message":"unauthorized","status":401}"#
        );
    }

    #[tokio::test]
    async fn invalid_guard_name_is_a_server_error_not_unauthorized() {
        let context = RequestContext::new("request", AppState::default());
        let admin = Identity::new(GuardName::new("admin").unwrap(), "1", "test").unwrap();
        context.set_identity(Arc::new(admin)).unwrap();
        assert_eq!(
            extract_as::<UppercaseAdmin>(Some(context)).await,
            Err((StatusCode::INTERNAL_SERVER_ERROR, false))
        );

        let context = RequestContext::new("request", AppState::default());
        assert_eq!(
            extract_as::<ReservedSystem>(Some(context)).await,
            Err((StatusCode::INTERNAL_SERVER_ERROR, false))
        );

        let invalid = invalid_guard("Admin", "upper case");
        assert_eq!(invalid.class(), FailureClass::Settled);
        assert!(!invalid.may_have_executed());
        assert_eq!(CallFailure::code(&invalid), "authentication_invalid_guard");
    }
}
