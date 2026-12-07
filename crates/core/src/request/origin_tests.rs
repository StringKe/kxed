use super::*;
use axum::body::{to_bytes, Body};
use axum::http::uri::Scheme;
use axum::http::{HeaderValue, Request, StatusCode};
use axum::routing::get;
use axum::Router;
use tower::ServiceExt;

async fn read_text(resp: axum::response::Response) -> String {
    let bytes = to_bytes(resp.into_body(), 4_096).await.unwrap();
    String::from_utf8(bytes.to_vec()).unwrap()
}

#[tokio::test]
async fn extracts_https_proxy_direct_http_and_ipv6_origins() {
    let router = Router::new().route(
        "/check",
        get(|origin: RequestOrigin| async move {
            format!(
                "{}|{}|{}|{:?}|{}|{}",
                origin.scheme(),
                origin.host(),
                origin.host_without_port(),
                origin.port(),
                origin.origin(),
                origin.resolve_path("/auth/callback")
            )
        }),
    );

    let mut req = Request::builder()
        .uri("/check")
        .header(HOST, "App.Example.COM.:443")
        .body(Body::empty())
        .unwrap();
    req.extensions_mut().insert(RequestScheme::Https);
    let resp = router.clone().oneshot(req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    assert_eq!(
        read_text(resp).await,
        "https|app.example.com:443|app.example.com|Some(443)|https://app.example.com|https://app.example.com/auth/callback"
    );

    let req = Request::builder()
        .uri("/check")
        .header(HOST, "localhost:8080")
        .body(Body::empty())
        .unwrap();
    let resp = router.clone().oneshot(req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    assert_eq!(
        read_text(resp).await,
        "http|localhost:8080|localhost|Some(8080)|http://localhost:8080|http://localhost:8080/auth/callback"
    );

    let mut req = Request::builder()
        .uri("/check")
        .header(HOST, "[2001:DB8::1]:8443")
        .body(Body::empty())
        .unwrap();
    req.extensions_mut().insert(Scheme::HTTPS);
    let resp = router.clone().oneshot(req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    assert_eq!(
        read_text(resp).await,
        "https|[2001:db8::1]:8443|[2001:db8::1]|Some(8443)|https://[2001:db8::1]:8443|https://[2001:db8::1]:8443/auth/callback"
    );
}

#[tokio::test]
async fn ignores_untrusted_forwarded_proto_and_builds_url() {
    let router = Router::new().route(
        "/url",
        get(|origin: RequestOrigin| async move {
            origin
                .url_builder()
                .join_path("/oauth/cb")
                .query("next", "/home")
                .build()
        }),
    );
    let req = Request::builder()
        .uri("/url")
        .header(HOST, "api.example.com:3000")
        .header("x-forwarded-proto", "https")
        .body(Body::empty())
        .unwrap();
    let resp = router.oneshot(req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    assert_eq!(
        read_text(resp).await,
        "http://api.example.com:3000/oauth/cb?next=%2Fhome"
    );
}

#[tokio::test]
async fn rejects_invalid_missing_and_duplicate_host_headers_with_400() {
    let router = Router::new().route(
        "/",
        get(|origin: RequestOrigin| async move { origin.to_string() }),
    );
    let bad_hosts = [
        "",
        "bad host.com",
        "evil.com/path",
        "user@evil.com",
        "-bad.com",
        "bad-.com",
        "example..com",
        "::1",
        "[::1",
        "example.com:99999",
        "example.com:abc",
    ];
    for bad in bad_hosts {
        let mut req = Request::builder().uri("/").body(Body::empty()).unwrap();
        if let Ok(value) = HeaderValue::from_str(bad) {
            req.headers_mut().insert(HOST, value);
        }
        let resp = router.clone().oneshot(req).await.unwrap();
        assert_eq!(resp.status(), StatusCode::BAD_REQUEST, "host={bad:?}");
    }

    assert!(parse_authority("example.com\r\nX-Injected: 1").is_err());

    let mut dup = Request::builder().uri("/").body(Body::empty()).unwrap();
    dup.headers_mut()
        .append(HOST, HeaderValue::from_static("a.example.com"));
    dup.headers_mut()
        .append(HOST, HeaderValue::from_static("b.example.com"));
    let resp = router.clone().oneshot(dup).await.unwrap();
    assert_eq!(resp.status(), StatusCode::BAD_REQUEST);

    let missing = Request::builder().uri("/").body(Body::empty()).unwrap();
    let resp = router.oneshot(missing).await.unwrap();
    assert_eq!(resp.status(), StatusCode::BAD_REQUEST);
}
