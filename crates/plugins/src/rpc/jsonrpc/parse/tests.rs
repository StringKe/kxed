use super::parse_call_object;
use serde_json::{Value, json};

#[test]
fn params_presence_and_error_ids_are_independent() {
    let cases = [
        (None, true),
        (Some(Value::Null), true),
        (Some(json!({})), true),
        (Some(json!([])), true),
        (Some(json!({"id": null, "items": [0, false]})), true),
        (Some(json!([null, {"x": 1}])), true),
        (Some(json!(0)), false),
        (Some(json!(false)), false),
        (Some(json!("null")), false),
    ];
    for id in [
        None,
        Some(Value::Null),
        Some(json!("订单")),
        Some(json!(i64::MIN)),
        Some(json!(u64::MAX)),
    ] {
        for (params, valid) in &cases {
            let mut request = json!({"jsonrpc": "2.0", "method": "orders.list"});
            if let Some(id) = &id {
                request["id"] = id.clone();
            }
            if let Some(params) = params {
                request["params"] = params.clone();
            }
            let result = parse_call_object(request, None);
            if *valid {
                let call = result.unwrap();
                assert_eq!(&call.params, params, "id={id:?}");
                assert_eq!(call.id.map(|value| json!(value)), id);
            } else {
                let Err(response) = result else {
                    panic!("非法入参被接受 {params:?}")
                };
                assert_eq!(response.error.unwrap().code, -32600);
                assert_eq!(json!(response.id), id.clone().unwrap_or(Value::Null));
            }
        }
    }
}

#[test]
fn is_length_limit_error_detects_direct_and_wrapped_limits() {
    use super::is_length_limit_error;
    use kxed_core::http::BodyLimitError;
    use std::io;

    assert!(is_length_limit_error(&BodyLimitError::TooLarge {
        limit: 16
    }));
    assert!(is_length_limit_error(&BodyLimitError::Read(Box::new(
        io::Error::new(io::ErrorKind::InvalidData, "length limit exceeded"),
    ))));
    assert!(is_length_limit_error(&BodyLimitError::Read(Box::new(
        io::Error::new(
            io::ErrorKind::InvalidData,
            "HTTP request body exceeds server.http.max_body_bytes",
        ),
    ))));
    assert!(!is_length_limit_error(&BodyLimitError::Read(Box::new(
        io::Error::other("connection reset"),
    ))));
}

#[tokio::test]
async fn oversized_body_returns_jsonrpc_error_instead_of_plain_413() {
    use crate::rpc::jsonrpc::JsonRpcRouter;
    use http_body_util::Limited;
    use kxed_core::RequestContext;
    use kxed_core::http::{Body, Request, StatusCode, to_bytes};
    use kxed_core::plugin::AppState;

    let router = JsonRpcRouter::new()
        .with_max_body_bytes(32)
        .into_router()
        .unwrap();

    let payload = json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "demo.echo",
        "params": { "blob": "x".repeat(64) }
    })
    .to_string();

    let mut req = Request::builder()
        .method("POST")
        .uri("/jsonrpc")
        .header("content-type", "application/json")
        .body(Body::from(payload.clone()))
        .unwrap();
    req.extensions_mut()
        .insert(RequestContext::new("req-jrpc-limit", AppState::default()));

    let resp = router.call_oneshot(req).await;
    assert_eq!(resp.status(), StatusCode::OK);
    let bytes = to_bytes(resp.into_body(), 4096).await.unwrap();
    let body: Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(body["jsonrpc"], json!("2.0"));
    assert_eq!(body["id"], Value::Null);
    assert_eq!(body["error"]["code"], json!(-32700));
    assert!(
        body["error"]["message"]
            .as_str()
            .is_some_and(|msg| msg.contains("body exceeds limit")),
        "unexpected error body: {body}"
    );

    let mut wrapped_req = Request::builder()
        .method("POST")
        .uri("/jsonrpc")
        .header("content-type", "application/json")
        .body(Body::new(Limited::new(Body::from(payload), 16)))
        .unwrap();
    wrapped_req.extensions_mut().insert(RequestContext::new(
        "req-jrpc-wrapped-limit",
        AppState::default(),
    ));

    let wrapped_resp = router.call_oneshot(wrapped_req).await;
    assert_eq!(wrapped_resp.status(), StatusCode::OK);
    let wrapped_bytes = to_bytes(wrapped_resp.into_body(), 4096).await.unwrap();
    let wrapped_body: Value = serde_json::from_slice(&wrapped_bytes).unwrap();
    assert_eq!(wrapped_body["error"]["code"], json!(-32700));
    assert!(
        wrapped_body["error"]["message"]
            .as_str()
            .is_some_and(|msg| msg.contains("body exceeds limit")),
        "outer Limited body error must map to BodyTooLarge: {wrapped_body}"
    );
}
