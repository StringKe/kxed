use super::*;
use crate::plugin::AppState;
use crate::{AppErrCode, ConfigLoader, RequestContext, StatusCode};
use axum::body::Body;
use axum::http::Request;
use axum::routing::get;
use axum::Router;
use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use std::time::Duration;
use tower::ServiceExt;

fn state(key: Option<u8>) -> AppState {
    let mut loader = ConfigLoader::testing();
    if let Some(byte) = key {
        loader = loader
            .with_override(
                "app.key",
                STANDARD.encode(std::array::from_fn::<u8, MIN_APP_KEY_BYTES, _>(|i| {
                    byte.wrapping_add((i as u8).wrapping_mul(37)) ^ (i as u8)
                })),
            )
            .unwrap();
    }
    let state = AppState::default();
    state.insert("test", loader.load().unwrap()).unwrap();
    state
}

fn routes() -> Router {
    let mail = Router::new()
        .route("/unsubscribe", get(|| async { "unsubscribed" }))
        .layer(require_signature());
    Router::new().nest("/mail", mail)
}

async fn call(state: &AppState, uri: &str) -> (StatusCode, Option<String>) {
    let mut request = Request::get(uri).body(Body::empty()).unwrap();
    request
        .extensions_mut()
        .insert(RequestContext::new("request", state.clone()));
    let response = routes().oneshot(request).await.unwrap();
    let code = response
        .extensions()
        .get::<AppErrCode>()
        .map(|code| code.as_str().to_owned());
    (response.status(), code)
}

fn signed(state: &AppState, url: &str, ttl: Option<Duration>) -> String {
    AppCtx::new(state.clone())
        .signer()
        .unwrap()
        .sign_url(url, ttl)
        .unwrap()
}

#[tokio::test]
async fn require_signature_admits_signed_urls_under_a_nested_router() {
    let state = state(Some(1));
    let url = signed(
        &state,
        "/mail/unsubscribe?u=7",
        Some(Duration::from_secs(3_600)),
    );
    assert_eq!(call(&state, &url).await, (StatusCode::OK, None));
    let forever = signed(&state, "/mail/unsubscribe?u=7", None);
    assert_eq!(call(&state, &forever).await.0, StatusCode::OK);
}

#[tokio::test]
async fn require_signature_rejects_missing_tampered_and_foreign_signatures() {
    let state = state(Some(1));
    let rejected = (StatusCode::FORBIDDEN, Some("signature_invalid".to_owned()));
    assert_eq!(call(&state, "/mail/unsubscribe?u=7").await, rejected);
    let url = signed(&state, "/mail/unsubscribe?u=7", None);
    assert_eq!(call(&state, &url.replace("u=7", "u=8")).await, rejected);
    let foreign = signed(&self::state(Some(2)), "/mail/unsubscribe?u=7", None);
    assert_eq!(call(&state, &foreign).await, rejected);
    let inner_path = signed(&state, "/unsubscribe?u=7", None);
    assert_eq!(call(&state, &format!("/mail{inner_path}")).await, rejected);
}

#[tokio::test]
async fn require_signature_fails_closed_without_app_key_or_request_context() {
    let unkeyed = state(None);
    assert_eq!(
        call(&unkeyed, "/mail/unsubscribe?signature=x").await,
        (
            StatusCode::INTERNAL_SERVER_ERROR,
            Some("app_key_missing".to_owned())
        )
    );
    let request = Request::get("/mail/unsubscribe")
        .body(Body::empty())
        .unwrap();
    let response = routes().oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
}
