use crate::{
    AuthorizationError, AuthorizationMetrics, AuthorizationOutcome as Outcome, AuthorizationService,
};
use axum::extract::{Request, State};
use axum::http::header::{RETRY_AFTER, WWW_AUTHENTICATE};
use axum::http::{HeaderValue, StatusCode};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use kxed_core::plugin::PublicHttpGraphs;
use kxed_core::{canonical_path, IdentitySet, RequestContext};
use std::sync::Arc;

type LayerState = (Arc<AuthorizationService>, Arc<AuthorizationMetrics>);

pub(crate) fn transform(
    service: Arc<AuthorizationService>,
    metrics: Arc<AuthorizationMetrics>,
) -> impl FnOnce(PublicHttpGraphs) -> PublicHttpGraphs + Send + 'static {
    let state: LayerState = (service, metrics);
    move |graphs| graphs.layer_all(axum::middleware::from_fn_with_state(state, authorize))
}

pub(crate) async fn authorize(
    State((service, metrics)): State<LayerState>,
    request: Request,
    next: Next,
) -> Response {
    let Some(context) = request.extensions().get::<RequestContext>() else {
        tracing::warn!(
            cause = "request_context_missing",
            "authorization unavailable"
        );
        metrics.record(None, Outcome::Unavailable);
        return Rejection::Unavailable.into_response();
    };
    let Some(path) = canonical_path(request.uri().path()) else {
        let identity = context.identity();
        metrics.record(
            identity.as_ref().map(|identity| identity.guard()),
            Outcome::BadRequest,
        );
        return Rejection::BadRequest.into_response();
    };
    if service.is_public_canonical(&path) {
        return next.run(request).await;
    }
    let Some(identity) = context.identity() else {
        // auth 标记了认证存储故障时身份缺席不是未登录，回 401 会让已登录用户被当成匿名。
        if context.identity_unavailable() {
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
        Ok(false) => (Outcome::Deny, Some(Rejection::Forbidden)),
        Err(AuthorizationError::InvalidRequest) => {
            (Outcome::BadRequest, Some(Rejection::Forbidden))
        }
        Err(AuthorizationError::GrantsUnavailable) => {
            (Outcome::Unavailable, Some(Rejection::Unavailable))
        }
    };
    metrics.record(Some(identity.guard()), outcome);
    match rejection {
        None => next.run(request).await,
        Some(rejection) => rejection.into_response(),
    }
}

enum Rejection {
    BadRequest,
    Unauthorized,
    Forbidden,
    Unavailable,
}

impl IntoResponse for Rejection {
    fn into_response(self) -> Response {
        match self {
            Self::BadRequest => (StatusCode::BAD_REQUEST, "invalid request path").into_response(),
            Self::Unauthorized => {
                let mut response = (StatusCode::UNAUTHORIZED, "unauthorized").into_response();
                response.headers_mut().insert(
                    WWW_AUTHENTICATE,
                    HeaderValue::from_static("Bearer realm=\"kxed\""),
                );
                response
            }
            Self::Forbidden => (StatusCode::FORBIDDEN, "forbidden").into_response(),
            Self::Unavailable => (
                StatusCode::SERVICE_UNAVAILABLE,
                [(RETRY_AFTER, HeaderValue::from_static("1"))],
                "authorization unavailable",
            )
                .into_response(),
        }
    }
}
