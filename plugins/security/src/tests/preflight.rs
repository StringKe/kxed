use super::support::{body_text, repository, secured};
use axum::body::Body;
use axum::http::header::{ACCESS_CONTROL_ALLOW_ORIGIN, ACCESS_CONTROL_REQUEST_METHOD, ORIGIN};
use axum::http::{Method, Request, StatusCode};
use axum::routing::options;
use axum::Router;
use serde_json::json;
use tower::ServiceExt;

const HANDLED: &str = "options handler";

fn routes() -> Router {
    Router::new().route("/", options(|| async { HANDLED }))
}

fn options_request(uri: &str, headers: &[(&str, &str)]) -> Request<Body> {
    let mut request = Request::builder().method(Method::OPTIONS).uri(uri);
    for (name, value) in headers {
        request = request.header(*name, *value);
    }
    request.body(Body::empty()).unwrap()
}

#[tokio::test]
async fn options_requests_reach_routes_and_the_rate_limit_by_default() {
    let repository = repository(&[
        ("security.rate_limit.requests_per_second", json!(1)),
        ("security.rate_limit.burst", json!(1)),
    ]);
    let mut app = secured(repository, routes(), None).await;
    let first = app
        .http
        .clone()
        .oneshot(options_request("/", &[]))
        .await
        .unwrap();
    assert_eq!(first.status(), StatusCode::OK);
    assert_eq!(body_text(first.into_body()).await, HANDLED);
    let limited = app
        .http
        .clone()
        .oneshot(options_request("/", &[]))
        .await
        .unwrap();
    assert_eq!(limited.status(), StatusCode::TOO_MANY_REQUESTS);
    app.manager.shutdown().await.unwrap();
}

#[tokio::test]
async fn configured_cors_answers_only_real_preflights() {
    let repository = repository(&[(
        "security.cors.allow_origins",
        json!(["https://client.example"]),
    )]);
    let mut app = secured(repository, routes(), None).await;
    let origin = (ORIGIN.as_str(), "https://client.example");

    let plain = app
        .http
        .clone()
        .oneshot(options_request("/", &[origin]))
        .await
        .unwrap();
    assert_eq!(plain.status(), StatusCode::OK);
    assert_eq!(body_text(plain.into_body()).await, HANDLED);

    let missing = app
        .http
        .clone()
        .oneshot(options_request("/missing", &[]))
        .await
        .unwrap();
    assert_eq!(missing.status(), StatusCode::NOT_FOUND);

    let preflight = options_request(
        "/",
        &[origin, (ACCESS_CONTROL_REQUEST_METHOD.as_str(), "POST")],
    );
    let preflight = app.http.oneshot(preflight).await.unwrap();
    assert!(preflight.status().is_success());
    assert_eq!(
        preflight.headers()[ACCESS_CONTROL_ALLOW_ORIGIN],
        "https://client.example"
    );
    assert_eq!(body_text(preflight.into_body()).await, "");
    app.manager.shutdown().await.unwrap();
}
