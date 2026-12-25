use crate::support::serve_router;
use kxed_core::http::extract::Json;
use kxed_core::http::response::IntoResponse;
use kxed_core::http::{Method, Router, StatusCode, header, post};
use kxed_plugins::http_client::{
    FakeResponse, HttpClient, HttpClientConfig, HttpClientError, HttpFake,
};
use kxed_plugins::rpc::jsonrpc::{
    JsonRpcClient, JsonRpcClientError, JsonRpcId, JsonRpcStrictResponseOptions,
};
use serde_json::{Value, json};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

fn raw_json_response(status: u16, body: &str) -> FakeResponse {
    FakeResponse::text(body)
        .with_status(status)
        .header("content-type", "application/json")
}

#[tokio::test]
async fn jsonrpc_client_strict_response_rejects_non_200_success_and_malformed_envelopes() {
    let fake = HttpFake::new().route(Method::POST, "https://rpc.example.com/jsonrpc", |request| {
        let body: Value = serde_json::from_slice(request.body()).unwrap();
        let method = body["method"].as_str().unwrap();
        match method {
            "ok.200" => raw_json_response(200, r#"{"jsonrpc":"2.0","id":"req-1","result":{"ok":true}}"#),
            "ok.201" => raw_json_response(201, r#"{"jsonrpc":"2.0","id":"req-2","result":{"ok":true}}"#),
            "ok.202" => raw_json_response(202, r#"{"jsonrpc":"2.0","id":"req-3","result":{"ok":true}}"#),
            "ok.204" => FakeResponse::status(204),
            "bad.unknown_top" => raw_json_response(
                200,
                r#"{"jsonrpc":"2.0","id":"req-4","result":1,"extra":"nope"}"#,
            ),
            "bad.unknown_error_field" => raw_json_response(
                200,
                r#"{"jsonrpc":"2.0","id":"req-5","error":{"code":-32000,"message":"bad","extra":1}}"#,
            ),
            "bad.dup_top" => raw_json_response(
                200,
                r#"{"jsonrpc":"2.0","id":"req-6","result":1,"result":2}"#,
            ),
            "bad.dup_nested" => raw_json_response(
                200,
                r#"{"jsonrpc":"2.0","id":"req-7","result":{"a":1,"a":2}}"#,
            ),
            "bad.both_result_and_error" => raw_json_response(
                200,
                r#"{"jsonrpc":"2.0","id":"req-8","result":1,"error":{"code":-32000,"message":"both"}}"#,
            ),
            "bad.both_with_null_error" => raw_json_response(
                200,
                r#"{"jsonrpc":"2.0","id":"req-9","result":1,"error":null}"#,
            ),
            "bad.both_with_null_result" => raw_json_response(
                200,
                r#"{"jsonrpc":"2.0","id":"req-10","result":null,"error":{"code":-32000,"message":"both"}}"#,
            ),
            "bad.id_mismatch" => raw_json_response(
                200,
                r#"{"jsonrpc":"2.0","id":11,"result":1}"#,
            ),
            "remote.valid_error" => raw_json_response(
                200,
                r#"{"jsonrpc":"2.0","id":"req-12","error":{"code":-32001,"message":"denied","data":{"platform_code":"AUTH_DENIED"}}}"#,
            ),
            _ => FakeResponse::status(500),
        }
    });

    let client = JsonRpcClient::new(HttpClient::fake(&fake), "https://rpc.example.com/jsonrpc")
        .with_strict_response(JsonRpcStrictResponseOptions::new());

    let ok = client
        .call_raw_with_id("req-1", "ok.200", json!({}))
        .await
        .unwrap();
    assert_eq!(ok["ok"], true);

    for (id, method, needle) in [
        ("req-2", "ok.201", "HTTP 200 OK"),
        ("req-3", "ok.202", "HTTP 200 OK"),
        ("req-4", "ok.204", "HTTP 200 OK"),
        ("req-4", "bad.unknown_top", "unknown field `extra`"),
        ("req-5", "bad.unknown_error_field", "unknown field `extra`"),
        ("req-6", "bad.dup_top", "duplicate field `result`"),
        ("req-7", "bad.dup_nested", "duplicate field `a`"),
        (
            "req-8",
            "bad.both_result_and_error",
            "both result and error",
        ),
        ("req-9", "bad.both_with_null_error", "both result and error"),
        (
            "req-10",
            "bad.both_with_null_result",
            "both result and error",
        ),
        ("req-11", "bad.id_mismatch", "did not match"),
    ] {
        let err = client
            .call_raw_with_id(id, method, json!({}))
            .await
            .unwrap_err();
        match err {
            JsonRpcClientError::Protocol { reason } => {
                assert!(
                    reason.contains(needle),
                    "method={method} expected `{needle}` in `{reason}`"
                );
            }
            other => panic!("method={method} expected Protocol error, got {other:?}"),
        }
    }

    let remote_err = client
        .call_raw_with_id("req-12", "remote.valid_error", json!({}))
        .await
        .unwrap_err();
    assert!(matches!(remote_err, JsonRpcClientError::Remote(_)));
    assert_eq!(remote_err.platform_code().as_deref(), Some("AUTH_DENIED"));
}

#[tokio::test]
async fn jsonrpc_client_strict_response_non_2xx_envelope_and_structured_gateway_errors() {
    let fake = HttpFake::new().route(Method::POST, "https://rpc.example.com/jsonrpc", |request| {
        let body: Value = serde_json::from_slice(request.body()).unwrap();
        match body["method"].as_str().unwrap() {
            "non2xx.valid_rpc" => raw_json_response(
                503,
                r#"{"jsonrpc":"2.0","id":"n-1","error":{"code":-32053,"message":"busy","data":{"platform_code":"UPSTREAM_BUSY"}}}"#,
            ),
            "non2xx.gateway_json" => raw_json_response(
                429,
                r#"{"error":"rate_limited","platform_code":"GW_429"}"#,
            )
            .header("retry-after", "5"),
            "non2xx.wrong_id" => raw_json_response(
                503,
                r#"{"jsonrpc":"2.0","id":"wrong-id","error":{"code":-32053,"message":"busy"}}"#,
            ),
            "non2xx.extra_field" => raw_json_response(
                503,
                r#"{"jsonrpc":"2.0","id":"n-4","error":{"code":-32053,"message":"busy"},"trace":"x"}"#,
            ),
            "non2xx.dup_field" => raw_json_response(
                429,
                r#"{"error":"rate_limited","platform_code":"A","platform_code":"B"}"#,
            ),
            "non2xx.both_fields" => raw_json_response(
                503,
                r#"{"jsonrpc":"2.0","id":"n-6","result":1,"error":{"code":-32053,"message":"busy"}}"#,
            ),
            "non2xx.returns_result" => raw_json_response(
                503,
                r#"{"jsonrpc":"2.0","id":"n-7","result":{"ok":true}}"#,
            ),
            _ => FakeResponse::status(500),
        }
    });

    let client = JsonRpcClient::new(HttpClient::fake(&fake), "https://rpc.example.com/jsonrpc")
        .with_strict_response(JsonRpcStrictResponseOptions::new());

    let valid_rpc = client
        .call_raw_with_id("n-1", "non2xx.valid_rpc", json!({}))
        .await
        .unwrap_err();
    assert_eq!(
        valid_rpc.http_status(),
        Some(StatusCode::SERVICE_UNAVAILABLE)
    );
    assert_eq!(valid_rpc.platform_code().as_deref(), Some("UPSTREAM_BUSY"));
    assert_eq!(valid_rpc.remote_error().unwrap().code, -32053);

    let gateway_err = client
        .call_raw_with_id("n-2", "non2xx.gateway_json", json!({}))
        .await
        .unwrap_err();
    assert_eq!(
        gateway_err.http_status(),
        Some(StatusCode::TOO_MANY_REQUESTS)
    );
    assert_eq!(gateway_err.platform_code().as_deref(), Some("GW_429"));
    assert_eq!(gateway_err.retry_after(), Some(Duration::from_secs(5)));

    for (id, method) in [
        ("n-3", "non2xx.wrong_id"),
        ("n-4", "non2xx.extra_field"),
        ("n-5", "non2xx.dup_field"),
        ("n-6", "non2xx.both_fields"),
        ("n-7", "non2xx.returns_result"),
    ] {
        let err = client
            .call_raw_with_id(id, method, json!({}))
            .await
            .unwrap_err();
        assert!(
            matches!(err, JsonRpcClientError::Protocol { .. }),
            "method={method} expected Protocol error, got {err:?}"
        );
    }
}

#[tokio::test]
async fn jsonrpc_client_direct_internal_transport_disables_redirect_and_retries_and_keeps_ssrf() {
    let target_hits = Arc::new(AtomicUsize::new(0));
    let unavailable_hits = Arc::new(AtomicUsize::new(0));

    let target_hits_clone = Arc::clone(&target_hits);
    let unavailable_hits_clone = Arc::clone(&unavailable_hits);
    let app = Router::new()
        .route(
            "/redirect",
            post(|| async {
                (
                    StatusCode::FOUND,
                    [(header::LOCATION, "/target")],
                    Json(json!({ "error": "redirected", "platform_code": "GW_REDIRECT" })),
                )
            }),
        )
        .route(
            "/target",
            post(move || {
                let hits = Arc::clone(&target_hits_clone);
                async move {
                    hits.fetch_add(1, Ordering::SeqCst);
                    Json(json!({ "jsonrpc": "2.0", "id": "r-1", "result": "followed" }))
                }
            }),
        )
        .route(
            "/unavailable",
            post(move || {
                let hits = Arc::clone(&unavailable_hits_clone);
                async move {
                    hits.fetch_add(1, Ordering::SeqCst);
                    (
                        StatusCode::SERVICE_UNAVAILABLE,
                        Json(json!({
                            "jsonrpc": "2.0",
                            "id": "u-1",
                            "error": {
                                "code": -32053,
                                "message": "upstream maintenance",
                                "data": { "platform_code": "INTERNAL_503" }
                            }
                        })),
                    )
                        .into_response()
                }
            }),
        );

    let base_url = serve_router(app).await;
    let http = HttpClient::new(&HttpClientConfig::default()).unwrap();

    // 1. 禁止重定向：收到 302 直接返回 HttpStatus，重定向目标 0 次命中
    let redirect_client = JsonRpcClient::new(http.clone(), format!("{base_url}/redirect"))
        .with_direct_internal_transport()
        .with_strict_response(JsonRpcStrictResponseOptions::new());
    let redirect_err = redirect_client
        .call_raw_with_id("r-1", "wallet.ping", json!({}))
        .await
        .unwrap_err();
    assert_eq!(redirect_err.http_status(), Some(StatusCode::FOUND));
    assert_eq!(redirect_err.platform_code().as_deref(), Some("GW_REDIRECT"));
    assert_eq!(target_hits.load(Ordering::SeqCst), 0);

    // 2. 禁止底层自动重试且非 2xx 保留原状态码与结构化错误：服务端命中严格为 1
    let unavailable_client = JsonRpcClient::new(http.clone(), format!("{base_url}/unavailable"))
        .with_direct_internal_transport()
        .with_strict_response(JsonRpcStrictResponseOptions::new());
    let unavailable_err = unavailable_client
        .call_raw_with_id(JsonRpcId::from("u-1"), "wallet.ping", json!({}))
        .await
        .unwrap_err();
    assert_eq!(
        unavailable_err.http_status(),
        Some(StatusCode::SERVICE_UNAVAILABLE)
    );
    assert_eq!(
        unavailable_err.platform_code().as_deref(),
        Some("INTERNAL_503")
    );
    assert_eq!(unavailable_hits.load(Ordering::SeqCst), 1);

    // 3. 叠加 only_public_targets 仍保留框架既有 SSRF 拦截
    let ssrf_client = JsonRpcClient::new(http, format!("{base_url}/unavailable"))
        .with_direct_internal_transport()
        .only_public_targets();
    let ssrf_err = ssrf_client
        .call_raw_with_id("s-1", "wallet.ping", json!({}))
        .await
        .unwrap_err();
    assert!(matches!(
        ssrf_err,
        JsonRpcClientError::Transport(HttpClientError::PrivateTarget { .. })
    ));
}
