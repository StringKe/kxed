use crate::support::{recording, request, statement};
use axum::body::Body;
use axum::http::{Request, StatusCode};
use http_body_util::BodyExt as _;
use kxed_core::ManagementRoutes;
use serde_json::Value;
use std::time::Duration;
use tower::ServiceExt as _;

async fn get(router: &axum::Router, uri: &str) -> (StatusCode, Value) {
    let request = Request::get(uri).body(Body::empty()).unwrap();
    let response = router.clone().oneshot(request).await.unwrap();
    let status = response.status();
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    (status, serde_json::from_slice(&bytes).unwrap())
}

fn routes(listed: &Value) -> Vec<(&str, u64)> {
    listed["requests"]
        .as_array()
        .unwrap()
        .iter()
        .map(|request| {
            (
                request["route"].as_str().unwrap(),
                request["status"].as_u64().unwrap(),
            )
        })
        .collect()
}

#[tokio::test]
async fn the_management_endpoint_lists_newest_first_and_filters() {
    let recording = recording(10).await;
    request("/orders", Some(200), || {
        statement(
            "SELECT * FROM orders WHERE id = $1",
            Duration::from_micros(250),
            false,
        );
    });
    request("/orders/{id}", Some(404), || {});
    request("/payments", Some(502), || tracing::warn!("gateway refused"));
    let router = recording
        .running
        .state::<ManagementRoutes>()
        .unwrap()
        .seal()
        .unwrap()
        .0;

    let (status, all) = get(&router, "/inspect/requests").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        (all["capacity"].as_u64(), all["recorded"].as_u64()),
        (Some(10), Some(3))
    );
    assert_eq!(
        routes(&all),
        [("/payments", 502), ("/orders/{id}", 404), ("/orders", 200)]
    );
    let orders = &all["requests"][2];
    assert_eq!(orders["statement_count"], 1);
    assert_eq!(
        orders["statements"][0]["sql"],
        "SELECT * FROM orders WHERE id = $1"
    );
    assert_eq!(orders["statements"][0]["elapsed_ms"], 0.25);
    assert_eq!(orders["elapsed_ms"], 1.5);
    assert_eq!(all["requests"][0]["logs"][0]["message"], "gateway refused");

    for (query, expected) in [
        ("status=5xx", vec![("/payments", 502)]),
        ("status=404", vec![("/orders/{id}", 404)]),
        ("route=%2Forders", vec![("/orders", 200)]),
        (
            "request_id=req&limit=2",
            vec![("/payments", 502), ("/orders/{id}", 404)],
        ),
        ("min_elapsed_ms=2", vec![]),
        ("limit=200&status=404", vec![("/orders/{id}", 404)]),
    ] {
        let (status, listed) = get(&router, &format!("/inspect/requests?{query}")).await;
        assert_eq!(status, StatusCode::OK, "{query}");
        assert_eq!(routes(&listed), expected, "{query}");
    }
    recording.finish().await;
}

#[tokio::test]
async fn malformed_filters_are_rejected_with_the_accepted_form() {
    let recording = recording(kxed_plugins::inspect::MAX_ENTRIES).await;
    let router = recording
        .running
        .state::<ManagementRoutes>()
        .unwrap()
        .seal()
        .unwrap()
        .0;
    for (query, hint) in [
        ("status=6xx", "status must be"),
        ("status=abc", "status must be"),
        ("limit=0", "limit must be between 1 and 200"),
        ("limit=201", "limit must be between 1 and 200"),
        ("min_elapsed_ms=-1", "min_elapsed_ms"),
        ("path=/orders", "unknown parameter"),
    ] {
        let (status, body) = get(&router, &format!("/inspect/requests?{query}")).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{query}");
        assert_eq!(body["error"], "invalid_query", "{query}");
        let message = body["message"].as_str().unwrap();
        assert!(message.contains(hint), "{query}: {message}");
    }
    recording.finish().await;
}
