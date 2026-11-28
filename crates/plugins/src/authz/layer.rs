use crate::authz::{
    AuthorizationError, AuthorizationMetrics, AuthorizationOutcome as Outcome, AuthorizationService,
};
use axum::extract::Request;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use kxed_core::plugin::PublicHttpGraphs;
use kxed_core::{canonical_path, AppErr, IdentitySet, RequestContext};
use std::convert::Infallible;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll};
use tower::{Layer, Service};

pub(crate) fn transform(
    service: Arc<AuthorizationService>,
    metrics: Arc<AuthorizationMetrics>,
) -> impl FnOnce(PublicHttpGraphs) -> PublicHttpGraphs + Send + 'static {
    move |graphs| graphs.layer_all(AuthorizeLayer { service, metrics })
}

/// 手写 Service 而不用 `from_fn`：每个请求少装箱一次 `Next` 与 extractor 适配，只装箱授权 future 本身。
#[derive(Clone)]
pub(crate) struct AuthorizeLayer {
    pub(crate) service: Arc<AuthorizationService>,
    pub(crate) metrics: Arc<AuthorizationMetrics>,
}

impl<S> Layer<S> for AuthorizeLayer {
    type Service = Authorize<S>;

    fn layer(&self, inner: S) -> Self::Service {
        Authorize {
            inner,
            layer: self.clone(),
        }
    }
}

#[derive(Clone)]
pub(crate) struct Authorize<S> {
    inner: S,
    layer: AuthorizeLayer,
}

impl<S> Service<Request> for Authorize<S>
where
    S: Service<Request, Response = Response, Error = Infallible> + Clone + Send + 'static,
    S::Future: Send + 'static,
{
    type Response = Response;
    type Error = Infallible;
    type Future = Pin<Box<dyn Future<Output = Result<Response, Infallible>> + Send>>;

    fn poll_ready(&mut self, context: &mut Context<'_>) -> Poll<Result<(), Infallible>> {
        self.inner.poll_ready(context)
    }

    fn call(&mut self, request: Request) -> Self::Future {
        let clone = self.inner.clone();
        let ready = std::mem::replace(&mut self.inner, clone);
        let layer = self.layer.clone();
        Box::pin(async move { Ok(authorize(&layer.service, &layer.metrics, request, ready).await) })
    }
}

async fn authorize<S>(
    service: &AuthorizationService,
    metrics: &AuthorizationMetrics,
    request: Request,
    mut next: S,
) -> Response
where
    S: Service<Request, Response = Response, Error = Infallible>,
{
    let Some(context) = request.extensions().get::<RequestContext>() else {
        tracing::warn!(
            cause = "request_context_missing",
            "authorization unavailable"
        );
        metrics.record(None, Outcome::Unavailable);
        return Rejection::Unavailable.into_response();
    };
    let raw_path = request.uri().path();
    let Some(path) = canonical_path(raw_path) else {
        let identity = context.identity();
        metrics.record(
            identity.as_ref().map(|identity| identity.guard()),
            Outcome::BadRequest,
        );
        return Rejection::BadRequest.into_response();
    };
    if service.is_public_request(request.method(), raw_path, &path) {
        let Ok(response) = next.call(request).await;
        return response;
    }
    let Some(identity) = context.identity() else {
        // auth 标记了认证存储故障时身份缺席不是未登录，回 401 会让已登录用户被当成匿名。
        if context.is_identity_unavailable() {
            let guard = context.identities().and_then(IdentitySet::primary_guard);
            metrics.record(guard, Outcome::Unavailable);
            return Rejection::Unavailable.into_response();
        }
        metrics.record(None, Outcome::Unauthorized);
        return Rejection::Unauthorized.into_response();
    };
    let decision = service
        .decide(&identity, &path, request.method().as_str())
        .await;
    let (outcome, rejection) = match decision {
        Ok(true) => (Outcome::Allow, None),
        Ok(false) | Err(AuthorizationError::Forbidden) => {
            (Outcome::Deny, Some(Rejection::Forbidden))
        }
        Err(AuthorizationError::InvalidRequest) => {
            (Outcome::BadRequest, Some(Rejection::Forbidden))
        }
        Err(AuthorizationError::GrantsUnavailable) => {
            (Outcome::Unavailable, Some(Rejection::Unavailable))
        }
        // 数据不合规不是依赖故障，计入 unavailable 会让依赖故障告警误报；授权没有通过，按 deny 计。
        Err(AuthorizationError::GrantsInvalid) => (Outcome::Deny, Some(Rejection::InvalidGrants)),
    };
    metrics.record(Some(identity.guard()), outcome);
    match rejection {
        None => {
            let Ok(response) = next.call(request).await;
            response
        }
        Some(rejection) => rejection.into_response(),
    }
}

enum Rejection {
    BadRequest,
    Unauthorized,
    Forbidden,
    Unavailable,
    InvalidGrants,
}

impl IntoResponse for Rejection {
    fn into_response(self) -> Response {
        match self {
            Self::BadRequest => AppErr::new(StatusCode::BAD_REQUEST, "invalid request path")
                .with_code("invalid_request_path"),
            Self::Unauthorized => AppErr::unauthorized(),
            Self::Forbidden => AppErr::forbidden(),
            Self::Unavailable => AppErr::authorization_unavailable(),
            Self::InvalidGrants => AuthorizationError::GrantsInvalid.into(),
        }
        .into_response()
    }
}
