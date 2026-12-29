use crate::support::{recording, request, statement};
use http_body_util::BodyExt as _;
use kxed_core::ManagementRoutes;
use kxed_core::http::body::Body;
use kxed_core::http::{Request, Router, StatusCode, header};
use serde_json::{Value, json};
use std::time::Duration;

async fn mcp_post(router: &Router, payload: Value) -> (StatusCode, Option<Value>) {
    let request = Request::post("/inspect/mcp")
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(payload.to_string()))
        .unwrap();
    let response = router.call_oneshot(request).await;
    let status = response.status();
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    let body = (!bytes.is_empty()).then(|| serde_json::from_slice(&bytes).unwrap());
    (status, body)
}

#[tokio::test]
async fn inspect_mcp_exposes_requests_errors_and_repeated_sql_diagnostics() {
    let recording = recording(10).await;
    request("/orders", Some(200), || {
        for _ in 0..4 {
            statement(
                "SELECT * FROM order_items WHERE order_id = $1",
                Duration::from_micros(300),
                false,
            );
        }
    });
    request("/orders/{id}", Some(200), || {
        statement(
            "SELECT * FROM orders WHERE id = $1",
            Duration::from_micros(100),
            false,
        );
    });
    request("/payments", Some(502), || {
        tracing::error!("upstream gateway timeout")
    });

    let router = recording
        .running
        .state::<ManagementRoutes>()
        .unwrap()
        .seal()
        .unwrap()
        .0;

    let (status, init) = mcp_post(
        &router,
        json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize" }),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let init = init.unwrap();
    assert_eq!(init["result"]["serverInfo"]["name"], "kxed-inspect");

    let (_, listed) = mcp_post(
        &router,
        json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/list" }),
    )
    .await;
    let listed = listed.unwrap();
    let names: Vec<&str> = listed["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|tool| tool["name"].as_str().unwrap())
        .collect();
    assert_eq!(
        names,
        [
            "inspect_requests",
            "inspect_errors",
            "inspect_slow_sql",
            "inspect_panels"
        ]
    );

    let (_, errors) = mcp_post(
        &router,
        json!({
            "jsonrpc": "2.0",
            "id": 3,
            "method": "tools/call",
            "params": { "name": "inspect_errors", "arguments": { "limit": 5 } }
        }),
    )
    .await;
    let errors = errors.unwrap();
    let structured = &errors["result"]["structuredContent"];
    assert_eq!(structured["errors"].as_array().unwrap().len(), 1);
    assert_eq!(structured["errors"][0]["route"], "/payments");
    assert_eq!(structured["errors"][0]["status"], 502);

    let (_, slow_sql) = mcp_post(
        &router,
        json!({
            "jsonrpc": "2.0",
            "id": 4,
            "method": "tools/call",
            "params": { "name": "inspect_slow_sql", "arguments": { "min_repeats": 3, "min_elapsed_ms": 9999 } }
        }),
    )
    .await;
    let slow_sql = slow_sql.unwrap();
    let flagged = &slow_sql["result"]["structuredContent"]["flagged_requests"];
    assert_eq!(flagged.as_array().unwrap().len(), 1);
    assert_eq!(flagged[0]["route"], "/orders");
    assert_eq!(flagged[0]["flagged_statements"][0]["count"], 4);

    let (accepted, none) = mcp_post(
        &router,
        json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }),
    )
    .await;
    assert_eq!(accepted, StatusCode::ACCEPTED);
    assert!(none.is_none());

    recording.finish().await;
}
