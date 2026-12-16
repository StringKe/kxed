use super::support::{body_text, repository, secured};
use crate::security::SecurityConfig;
use axum::body::Body;
use axum::http::header::{
    ACCESS_CONTROL_ALLOW_HEADERS, ACCESS_CONTROL_ALLOW_ORIGIN, ACCESS_CONTROL_REQUEST_HEADERS,
    ACCESS_CONTROL_REQUEST_METHOD, ORIGIN, VARY,
};
use axum::http::{Method, Request, StatusCode};
use axum::routing::{get, options};
use axum::Router;
use serde_json::json;
use tower::ServiceExt;

const HANDLED: &str = "options handler";
const CSRF_HEADER: &str = "x-csrf-token";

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

async fn allowed_headers(overrides: &[(&str, serde_json::Value)]) -> String {
    let mut values = vec![(
        "security.cors.allow_origins",
        json!(["https://client.example"]),
    )];
    values.extend(overrides.iter().cloned());
    let mut app = secured(repository(&values), routes(), None).await;
    let preflight = options_request(
        "/",
        &[
            (ORIGIN.as_str(), "https://client.example"),
            (ACCESS_CONTROL_REQUEST_METHOD.as_str(), "PUT"),
            (ACCESS_CONTROL_REQUEST_HEADERS.as_str(), "x-csrf-token"),
        ],
    );
    let preflight = app.http.oneshot(preflight).await.unwrap();
    assert!(preflight.status().is_success());
    let allowed = preflight.headers()[ACCESS_CONTROL_ALLOW_HEADERS]
        .to_str()
        .unwrap()
        .to_owned();
    app.manager.shutdown().await.unwrap();
    allowed
}

fn header_list(value: &str) -> Vec<&str> {
    value.split(',').map(str::trim).collect()
}

#[tokio::test]
async fn default_preflight_allows_the_session_csrf_header() {
    let allowed = allowed_headers(&[]).await;
    assert_eq!(
        header_list(&allowed),
        ["accept", "authorization", "content-type", CSRF_HEADER]
    );
}

#[tokio::test]
async fn configured_allow_headers_replace_the_default_list() {
    let allowed = allowed_headers(&[(
        "security.cors.allow_headers",
        json!(["X-CSRF-Token", "traceparent"]),
    )])
    .await;
    assert_eq!(header_list(&allowed), [CSRF_HEADER, "traceparent"]);
}

#[tokio::test]
async fn exempt_path_prefixes_skip_cors_on_segment_boundaries_only() {
    let repository = repository(&[
        (
            "security.cors.allow_origins",
            json!(["https://client.example"]),
        ),
        ("security.cors.exempt_path_prefixes", json!(["/assets"])),
    ]);
    let routes = Router::new().fallback(get(|| async { "ok" }));
    let mut app = secured(repository, routes, None).await;
    let cors_headers = |path: &'static str| {
        let http = app.http.clone();
        async move {
            let request = Request::get(path)
                .header(ORIGIN, "https://client.example")
                .body(Body::empty())
                .unwrap();
            let response = http.oneshot(request).await.unwrap();
            assert_eq!(response.status(), StatusCode::OK, "{path}");
            (
                response.headers().contains_key(VARY),
                response.headers().contains_key(ACCESS_CONTROL_ALLOW_ORIGIN),
            )
        }
    };
    for exempt in ["/assets", "/assets/kx.0123456789.png"] {
        assert_eq!(cors_headers(exempt).await, (false, false), "{exempt}");
    }
    // 段边界外的相似前缀、无法规范化的写法都继续走 CORS。
    for covered in ["/assetsx/a.png", "/api/x", "/assets/../api", "/assets//x"] {
        assert_eq!(cors_headers(covered).await, (true, true), "{covered}");
    }
    app.manager.shutdown().await.unwrap();
}

#[tokio::test]
async fn exempt_paths_skip_cors_on_exact_canonical_path_only() {
    let repository = repository(&[
        (
            "security.cors.allow_origins",
            json!(["https://client.example"]),
        ),
        (
            "security.cors.exempt_paths",
            json!(["/sw.js", "/manifest.webmanifest"]),
        ),
    ]);
    let routes = Router::new().fallback(get(|| async { "ok" }));
    let mut app = secured(repository, routes, None).await;
    let cors_headers = |path: &'static str| {
        let http = app.http.clone();
        async move {
            let request = Request::get(path)
                .header(ORIGIN, "https://client.example")
                .body(Body::empty())
                .unwrap();
            let response = http.oneshot(request).await.unwrap();
            assert_eq!(response.status(), StatusCode::OK, "{path}");
            (
                response.headers().contains_key(VARY),
                response.headers().contains_key(ACCESS_CONTROL_ALLOW_ORIGIN),
            )
        }
    };
    for exempt in ["/sw.js", "/manifest.webmanifest"] {
        assert_eq!(cors_headers(exempt).await, (false, false), "{exempt}");
    }
    for covered in [
        "/sw.js/extra",
        "/sw.jsx",
        "/./sw.js",
        "/manifest.webmanifest/sub",
        "/api/x",
    ] {
        assert_eq!(cors_headers(covered).await, (true, true), "{covered}");
    }
    app.manager.shutdown().await.unwrap();
}

#[test]
fn malformed_exempt_path_prefixes_are_rejected() {
    for (prefixes, expected) in [
        (json!(["/"]), "cors.exempt_path_prefixes[0]"),
        (json!(["/assets/"]), "cors.exempt_path_prefixes[0]"),
        (json!(["/a/../b"]), "cors.exempt_path_prefixes[0]"),
        (json!(["/assets", "/assets"]), "duplicate"),
    ] {
        let error = repository(&[("security.cors.exempt_path_prefixes", prefixes)])
            .config::<SecurityConfig>()
            .err()
            .expect("invalid exempt_path_prefixes must fail");
        assert!(error.to_string().contains(expected), "{error}");
    }
    for (paths, expected) in [
        (json!(["/"]), "cors.exempt_paths[0]"),
        (json!(["/sw.js/"]), "cors.exempt_paths[0]"),
        (json!(["/a/../sw.js"]), "cors.exempt_paths[0]"),
        (json!(["/sw.js", "/sw.js"]), "duplicate"),
    ] {
        let error = repository(&[("security.cors.exempt_paths", paths)])
            .config::<SecurityConfig>()
            .err()
            .expect("invalid exempt_paths must fail");
        assert!(error.to_string().contains(expected), "{error}");
    }
}

#[test]
fn malformed_allow_headers_are_rejected() {
    let too_many = (0..65)
        .map(|index| format!("x-h{index}"))
        .collect::<Vec<_>>();
    for (headers, expected) in [
        (json!(["accept", "bad header"]), "cors.allow_headers[1]"),
        (json!(["x-a\r\nx-b"]), "cors.allow_headers[0]"),
        (json!([""]), "cors.allow_headers[0]"),
        (json!(["*"]), "`*` is not accepted"),
        (
            json!(["x-csrf-token", "X-CSRF-TOKEN"]),
            "cors.allow_headers[1] duplicates",
        ),
        (json!(too_many), "at most 64"),
    ] {
        let error = repository(&[("security.cors.allow_headers", headers)])
            .config::<SecurityConfig>()
            .err()
            .expect("invalid allow_headers must fail");
        assert!(error.to_string().contains(expected), "{error}");
    }
    let empty = repository(&[("security.cors.allow_headers", json!([]))])
        .config::<SecurityConfig>()
        .unwrap();
    assert!(empty.cors.allow_headers.is_empty());
}
