use crate::{AuthorizationError, AuthorizationService};
use axum::extract::{Request, State};
use axum::http::header::WWW_AUTHENTICATE;
use axum::http::{HeaderValue, StatusCode};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use kxed_core::plugin::PublicHttpGraphs;
use kxed_core::RequestContext;
use std::sync::Arc;

pub(crate) fn transform(
    service: Arc<AuthorizationService>,
) -> impl FnOnce(PublicHttpGraphs) -> PublicHttpGraphs + Send + 'static {
    move |graphs| graphs.layer_all(axum::middleware::from_fn_with_state(service, authorize))
}

async fn authorize(
    State(service): State<Arc<AuthorizationService>>,
    request: Request,
    next: Next,
) -> Response {
    let Some(context) = request.extensions().get::<RequestContext>() else {
        return Rejection::Unavailable.into_response();
    };
    let path = request.uri().path();
    if service.is_public_path(path) {
        return next.run(request).await;
    }
    let Some(identity) = context.identity() else {
        return Rejection::Unauthorized.into_response();
    };
    let decision = service
        .authorize(&identity, path, request.method().as_str())
        .await;
    match decision {
        Ok(true) => next.run(request).await,
        Ok(false) | Err(AuthorizationError::InvalidRequest) => Rejection::Forbidden.into_response(),
        Err(AuthorizationError::EngineUnavailable | AuthorizationError::GrantsUnavailable) => {
            Rejection::Unavailable.into_response()
        }
    }
}

enum Rejection {
    Unauthorized,
    Forbidden,
    Unavailable,
}

impl IntoResponse for Rejection {
    fn into_response(self) -> Response {
        match self {
            Self::Unauthorized => {
                let mut response = (StatusCode::UNAUTHORIZED, "unauthorized").into_response();
                response.headers_mut().insert(
                    WWW_AUTHENTICATE,
                    HeaderValue::from_static("Bearer realm=\"kxed\""),
                );
                response
            }
            Self::Forbidden => (StatusCode::FORBIDDEN, "forbidden").into_response(),
            Self::Unavailable => {
                (StatusCode::SERVICE_UNAVAILABLE, "authorization unavailable").into_response()
            }
        }
    }
}
