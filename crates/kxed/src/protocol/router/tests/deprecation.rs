//! 弃用组的响应带 RFC 9745 `Deprecation` 与 RFC 8594 `Sunset`，只作用于这一组。

use crate::protocol::{get, Router, Ws};
use crate::AppErr;
use axum::body::Body;
use axum::http::{HeaderMap, HeaderValue, Method, StatusCode};
use axum::response::IntoResponse;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

fn at(secs: u64) -> SystemTime {
    UNIX_EPOCH + Duration::from_secs(secs)
}

/// 2026-01-01T00:00:00Z 与 2027-01-01T00:00:00Z。
const SINCE: u64 = 1_767_225_600;
const SUNSET: u64 = 1_798_761_600;

async fn headers_of(router: &Router, path: &str) -> (StatusCode, HeaderMap) {
    headers_for(router, Method::GET, path).await
}

async fn headers_for(router: &Router, method: Method, path: &str) -> (StatusCode, HeaderMap) {
    let request = axum::http::Request::builder()
        .method(method)
        .uri(path)
        .body(Body::empty())
        .expect("request");
    let mut service = router.inner.clone();
    let response = tower_service::Service::call(&mut service, request)
        .await
        .expect("infallible");
    (response.status(), response.headers().clone())
}

fn header<'a>(headers: &'a HeaderMap, name: &str) -> Option<&'a str> {
    headers.get(name).and_then(|value| value.to_str().ok())
}

fn versioned() -> Router {
    let mut router = Router::new();
    router
        .route("/v2/orders", get(|| async { "v2" }))
        .group("/v1", |v1| {
            v1.deprecated(at(SINCE))
                .sunset(at(SUNSET))
                .route("/orders", get(|| async { "v1" }))
                .route(
                    "/own",
                    get(|| async {
                        let mut headers = HeaderMap::new();
                        headers.insert("deprecation", HeaderValue::from_static("@1"));
                        (headers, "own").into_response()
                    }),
                )
                .group("/beta", |beta| {
                    beta.deprecated(at(SUNSET))
                        .route("/x", get(|| async { "x" }));
                });
        });
    assert!(
        router.startup_errors.is_empty(),
        "{:?}",
        router.startup_errors
    );
    router
}

#[tokio::test]
async fn deprecated_group_stamps_rfc_headers_on_its_responses_only() {
    let router = versioned();
    let (status, headers) = headers_of(&router, "/v1/orders").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(header(&headers, "deprecation"), Some("@1767225600"));
    assert_eq!(
        header(&headers, "sunset"),
        Some("Fri, 01 Jan 2027 00:00:00 GMT")
    );

    let (_, outside) = headers_of(&router, "/v2/orders").await;
    assert_eq!(header(&outside, "deprecation"), None);
    assert_eq!(header(&outside, "sunset"), None);
    let (status, unmatched) = headers_of(&router, "/v1/missing").await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(header(&unmatched, "deprecation"), None);
    let (status, wrong_method) = headers_for(&router, Method::DELETE, "/v1/orders").await;
    assert_eq!(status, StatusCode::METHOD_NOT_ALLOWED);
    assert_eq!(
        header(&wrong_method, "deprecation"),
        Some("@1767225600"),
        "a 405 on a path of the group is still a response of the group"
    );
}

#[tokio::test]
async fn deprecated_headers_keep_the_handler_and_inner_group_values() {
    let router = versioned();
    let (_, own) = headers_of(&router, "/v1/own").await;
    assert_eq!(header(&own, "deprecation"), Some("@1"));
    assert_eq!(
        header(&own, "sunset"),
        Some("Fri, 01 Jan 2027 00:00:00 GMT")
    );

    let (_, inner) = headers_of(&router, "/v1/beta/x").await;
    assert_eq!(header(&inner, "deprecation"), Some("@1798761600"));
    assert_eq!(
        header(&inner, "sunset"),
        Some("Fri, 01 Jan 2027 00:00:00 GMT"),
        "the outer group still adds the header the inner one left out"
    );
}

#[test]
fn deprecated_group_rejects_bad_times_websocket_routes_and_empty_groups() {
    type Configure = fn(&mut crate::http::RouteGroup);
    let cases: [(&str, Configure); 4] = [
        ("sunset must not be earlier than deprecated", |group| {
            group
                .deprecated(at(SUNSET))
                .sunset(at(SINCE))
                .route("/a", get(|| async {}));
        }),
        ("must not be before 1970", |group| {
            group
                .deprecated(UNIX_EPOCH - Duration::from_secs(1))
                .route("/a", get(|| async {}));
        }),
        ("never reach a WebSocket route", |group| {
            group
                .deprecated(at(SINCE))
                .ws("/live", |_: Ws| async { Ok::<(), AppErr>(()) });
        }),
        ("is deprecated but has no routes", |group| {
            group.sunset(at(SUNSET));
        }),
    ];
    for (expected, configure) in cases {
        let mut router = Router::new();
        router.group("/v1", configure);
        assert_eq!(
            router.startup_errors.len(),
            1,
            "{expected}: {:?}",
            router.startup_errors
        );
        assert!(
            router.startup_errors[0].contains(expected),
            "{expected}: {:?}",
            router.startup_errors
        );
    }
}
