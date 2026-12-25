//! 覆盖 JSON-RPC 2.0 `params` 存在性约束与自定义分发上下文 `params_present` / `raw_params()` 区分语义。

use super::support::{boot, post_json, with_test_context};
use kxed_core::http::extract::Json;
use kxed_core::http::response::IntoResponse;
use kxed_core::http::{Response, StatusCode};
use kxed_plugins::rpc::jsonrpc::{
    INVALID_PARAMS, INVALID_REQUEST, JsonRpcCallCtx, JsonRpcDispatchResult, JsonRpcDispatcher,
    JsonRpcFuture, JsonRpcPlugin, JsonRpcProtocolErrorCtx, JsonRpcProtocolErrorKind,
    JsonRpcResponse, JsonRpcRouter, JsonRpcStrictSingleOptions,
};
use serde_json::{Value, json};
use std::sync::Arc;

struct InspectParamsDispatcher;

impl JsonRpcDispatcher for InspectParamsDispatcher {
    fn dispatch<'a>(&'a self, call: JsonRpcCallCtx) -> JsonRpcFuture<'a, JsonRpcDispatchResult> {
        Box::pin(async move {
            if call.method == "inspect.dispatch" {
                JsonRpcDispatchResult::Handled(Ok(json!({
                    "params_present": call.params_present,
                    "raw_params_is_some": call.raw_params().is_some(),
                    "raw_params": call.raw_params().cloned(),
                    "params": call.params,
                })))
            } else {
                JsonRpcDispatchResult::NotHandled
            }
        })
    }
}

fn kind_tagging_formatter() -> Arc<impl Fn(JsonRpcProtocolErrorCtx<'_>) -> Response> {
    Arc::new(|ctx: JsonRpcProtocolErrorCtx<'_>| {
        let kind = match ctx.kind {
            JsonRpcProtocolErrorKind::InvalidRequest => "InvalidRequest",
            JsonRpcProtocolErrorKind::InvalidParams => "InvalidParams",
            other => panic!("unexpected protocol error kind: {other:?}"),
        };
        let enriched = ctx.error.with_data(json!({ "kind": kind }));
        Json(JsonRpcResponse::err(ctx.id, enriched)).into_response()
    })
}

#[tokio::test]
async fn custom_dispatcher_and_handler_distinguish_omitted_params_from_explicit_null() {
    let plugin = JsonRpcPlugin::new()
        .with_path("/params-ctx")
        .with_dispatcher(Arc::new(InspectParamsDispatcher))
        .with_method_handler("inspect.handler", |call| async move {
            Ok(json!({
                "params_present": call.params_present,
                "raw_params_is_some": call.raw_params().is_some(),
                "raw_params": call.raw_params().cloned(),
                "params": call.params,
            }))
        });

    let mut running = boot(plugin).await;
    let http = with_test_context(running.http().unwrap(), running.app_state());

    for method in ["inspect.handler", "inspect.dispatch"] {
        // 省略 params：params 为 Value::Null，但 params_present=false 且 raw_params()=None
        let (status, body) = post_json(
            &http,
            "/params-ctx",
            &[],
            &json!({ "jsonrpc": "2.0", "id": "omitted", "method": method }),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        let result = &body.unwrap()["result"];
        assert_eq!(result["params_present"], false);
        assert_eq!(result["raw_params_is_some"], false);
        assert_eq!(result["raw_params"], Value::Null);
        assert_eq!(result["params"], Value::Null);

        // 显式 params: null：params 为 Value::Null，且 params_present=true、raw_params()=Some(&Value::Null)
        let (status, body) = post_json(
            &http,
            "/params-ctx",
            &[],
            &json!({ "jsonrpc": "2.0", "id": "explicit-null", "method": method, "params": null }),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        let result = &body.unwrap()["result"];
        assert_eq!(result["params_present"], true);
        assert_eq!(result["raw_params_is_some"], true);
        assert_eq!(result["raw_params"], Value::Null);
        assert_eq!(result["params"], Value::Null);

        // 对象 params: {}
        let (status, body) = post_json(
            &http,
            "/params-ctx",
            &[],
            &json!({ "jsonrpc": "2.0", "id": "obj", "method": method, "params": { "k": 1 } }),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        let result = &body.unwrap()["result"];
        assert_eq!(result["params_present"], true);
        assert_eq!(result["raw_params_is_some"], true);
        assert_eq!(result["raw_params"], json!({ "k": 1 }));
        assert_eq!(result["params"], json!({ "k": 1 }));

        // 数组 params: [1, "a"]
        let (status, body) = post_json(
            &http,
            "/params-ctx",
            &[],
            &json!({ "jsonrpc": "2.0", "id": "arr", "method": method, "params": [1, "a"] }),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        let result = &body.unwrap()["result"];
        assert_eq!(result["params_present"], true);
        assert_eq!(result["raw_params_is_some"], true);
        assert_eq!(result["raw_params"], json!([1, "a"]));
        assert_eq!(result["params"], json!([1, "a"]));

        // 标量 params：协议层直接返回 -32600 并回显 id
        for scalar in [json!(0), json!(false), json!("text")] {
            let (status, body) = post_json(
                &http,
                "/params-ctx",
                &[],
                &json!({ "jsonrpc": "2.0", "id": "scalar", "method": method, "params": scalar }),
            )
            .await;
            assert_eq!(status, StatusCode::OK);
            let body = body.unwrap();
            assert_eq!(body["id"], "scalar");
            assert_eq!(body["error"]["code"], INVALID_REQUEST);
        }
    }

    running.shutdown().await.unwrap();
}

#[tokio::test]
async fn strict_single_require_params_field_rejects_omitted_and_allows_explicit_null_and_object() {
    let router = JsonRpcRouter::new()
        .with_path("/strict-params")
        .with_strict_single(JsonRpcStrictSingleOptions::new().with_require_params_field(true))
        .with_protocol_error_formatter(kind_tagging_formatter())
        .with_dispatcher(Arc::new(InspectParamsDispatcher));

    let mut running = boot(JsonRpcPlugin::from_router(router)).await;
    let http = with_test_context(running.http().unwrap(), running.app_state());

    // 省略 params 字段 -> -32600 InvalidRequest，回显 id
    let (status, body) = post_json(
        &http,
        "/strict-params",
        &[],
        &json!({ "jsonrpc": "2.0", "id": "req-omitted", "method": "inspect.dispatch" }),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let body = body.unwrap();
    assert_eq!(body["id"], "req-omitted");
    assert_eq!(body["error"]["code"], INVALID_REQUEST);
    assert_eq!(body["error"]["data"]["kind"], "InvalidRequest");

    // 显式 params: null -> 正常进入分发，params_present=true
    let (status, body) = post_json(
        &http,
        "/strict-params",
        &[],
        &json!({ "jsonrpc": "2.0", "id": "req-null", "method": "inspect.dispatch", "params": null }),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let body = body.unwrap();
    assert_eq!(body["id"], "req-null");
    assert_eq!(body["result"]["params_present"], true);
    assert_eq!(body["result"]["raw_params_is_some"], true);
    assert_eq!(body["result"]["params"], Value::Null);

    // 显式 params: {} 与 params: [] -> 均正常进入分发
    for (id, params) in [("req-obj", json!({})), ("req-arr", json!([]))] {
        let (status, body) = post_json(
            &http,
            "/strict-params",
            &[],
            &json!({ "jsonrpc": "2.0", "id": id, "method": "inspect.dispatch", "params": params }),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        let body = body.unwrap();
        assert_eq!(body["id"], id);
        assert_eq!(body["result"]["params_present"], true);
        assert_eq!(body["result"]["params"], params);
    }

    // 标量 params -> -32600 InvalidRequest
    for scalar in [json!(1), json!(true), json!("invalid")] {
        let (status, body) = post_json(
            &http,
            "/strict-params",
            &[],
            &json!({ "jsonrpc": "2.0", "id": "req-scalar", "method": "inspect.dispatch", "params": scalar }),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        let body = body.unwrap();
        assert_eq!(body["id"], "req-scalar");
        assert_eq!(body["error"]["code"], INVALID_REQUEST);
        assert_eq!(body["error"]["data"]["kind"], "InvalidRequest");
    }

    running.shutdown().await.unwrap();
}

#[tokio::test]
async fn require_params_field_interacts_cleanly_with_require_object_params_and_builder_order() {
    // 组合 1：同时启用 require_params_field 与 require_object_params
    let both = JsonRpcPlugin::new()
        .with_path("/both")
        .with_require_params_field(true)
        .with_require_object_params(true)
        .with_protocol_error_formatter(kind_tagging_formatter())
        .with_method_handler("echo", |call| async move {
            Ok(json!({ "present": call.params_present, "params": call.params }))
        });
    let mut running = boot(both).await;
    let http = with_test_context(running.http().unwrap(), running.app_state());

    // 省略 params 先命中 require_params_field -> -32600
    let (_, body) = post_json(
        &http,
        "/both",
        &[],
        &json!({ "jsonrpc": "2.0", "id": "b1", "method": "echo" }),
    )
    .await;
    let body = body.unwrap();
    assert_eq!(body["id"], "b1");
    assert_eq!(body["error"]["code"], INVALID_REQUEST);
    assert_eq!(body["error"]["data"]["kind"], "InvalidRequest");

    // 显式 null 与数组命中 require_object_params -> -32602
    for (id, params) in [("b2", Value::Null), ("b3", json!([1]))] {
        let (_, body) = post_json(
            &http,
            "/both",
            &[],
            &json!({ "jsonrpc": "2.0", "id": id, "method": "echo", "params": params }),
        )
        .await;
        let body = body.unwrap();
        assert_eq!(body["id"], id);
        assert_eq!(body["error"]["code"], INVALID_PARAMS);
        assert_eq!(body["error"]["data"]["kind"], "InvalidParams");
    }

    // 标量仍由帧解析拦截 -> -32600
    let (_, body) = post_json(
        &http,
        "/both",
        &[],
        &json!({ "jsonrpc": "2.0", "id": "b4", "method": "echo", "params": "scalar" }),
    )
    .await;
    let body = body.unwrap();
    assert_eq!(body["id"], "b4");
    assert_eq!(body["error"]["code"], INVALID_REQUEST);

    // 对象参数正常通过
    let (_, body) = post_json(
        &http,
        "/both",
        &[],
        &json!({ "jsonrpc": "2.0", "id": "b5", "method": "echo", "params": { "a": 1 } }),
    )
    .await;
    let body = body.unwrap();
    assert_eq!(
        body["result"],
        json!({ "present": true, "params": { "a": 1 } })
    );
    running.shutdown().await.unwrap();

    // 组合 2：仅启用 require_object_params（保持既有零破坏语义：省略、null、数组均返 -32602）
    let object_only = JsonRpcPlugin::new()
        .with_path("/obj-only")
        .with_require_object_params(true)
        .with_method_handler("echo", |call| async move { Ok(call.params) });
    let mut running = boot(object_only).await;
    let http = with_test_context(running.http().unwrap(), running.app_state());

    for payload in [
        json!({ "jsonrpc": "2.0", "id": "o1", "method": "echo" }),
        json!({ "jsonrpc": "2.0", "id": "o2", "method": "echo", "params": null }),
        json!({ "jsonrpc": "2.0", "id": "o3", "method": "echo", "params": [] }),
    ] {
        let (_, body) = post_json(&http, "/obj-only", &[], &payload).await;
        assert_eq!(body.unwrap()["error"]["code"], INVALID_PARAMS);
    }
    running.shutdown().await.unwrap();

    // 组合 3：先 with_require_params_field(true) 再 with_strict_single(default) 不被意外覆写
    let router_keep = JsonRpcRouter::new()
        .with_path("/keep")
        .with_require_params_field(true)
        .with_strict_single(JsonRpcStrictSingleOptions::new())
        .with_method_handler("echo", |call| async move {
            Ok(json!({ "present": call.params_present }))
        });
    let mut running = boot(JsonRpcPlugin::from_router(router_keep)).await;
    let http = with_test_context(running.http().unwrap(), running.app_state());

    let (_, omitted) = post_json(
        &http,
        "/keep",
        &[],
        &json!({ "jsonrpc": "2.0", "id": "k1", "method": "echo" }),
    )
    .await;
    assert_eq!(omitted.unwrap()["error"]["code"], INVALID_REQUEST);
    let (_, explicit_null) = post_json(
        &http,
        "/keep",
        &[],
        &json!({ "jsonrpc": "2.0", "id": "k2", "method": "echo", "params": null }),
    )
    .await;
    assert_eq!(explicit_null.unwrap()["result"]["present"], true);
    running.shutdown().await.unwrap();

    // 组合 4：with_strict_single 启用后再显式关闭 with_require_params_field(false)
    let router_override = JsonRpcRouter::new()
        .with_path("/override")
        .with_strict_single(JsonRpcStrictSingleOptions::new().with_require_params_field(true))
        .with_require_params_field(false)
        .with_method_handler("echo", |call| async move {
            Ok(json!({ "present": call.params_present, "raw_is_some": call.raw_params().is_some() }))
        });
    let mut running = boot(JsonRpcPlugin::from_router(router_override)).await;
    let http = with_test_context(running.http().unwrap(), running.app_state());

    let (_, omitted) = post_json(
        &http,
        "/override",
        &[],
        &json!({ "jsonrpc": "2.0", "id": "ov1", "method": "echo" }),
    )
    .await;
    assert_eq!(
        omitted.unwrap()["result"],
        json!({ "present": false, "raw_is_some": false })
    );
    running.shutdown().await.unwrap();
}

#[tokio::test]
async fn require_params_field_applies_to_each_item_in_batch() {
    let plugin = JsonRpcPlugin::new()
        .with_path("/batch-params")
        .with_require_params_field(true)
        .with_method_handler("echo", |call| async move {
            Ok(json!({ "present": call.params_present, "params": call.params }))
        });
    let mut running = boot(plugin).await;
    let http = with_test_context(running.http().unwrap(), running.app_state());

    let (status, body) = post_json(
        &http,
        "/batch-params",
        &[],
        &json!([
            { "jsonrpc": "2.0", "id": "1", "method": "echo" },
            { "jsonrpc": "2.0", "id": "2", "method": "echo", "params": null },
            { "jsonrpc": "2.0", "id": "3", "method": "echo", "params": { "ok": true } }
        ]),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let list = body.unwrap();
    let items = list.as_array().unwrap();
    assert_eq!(items.len(), 3);
    assert_eq!(items[0]["id"], "1");
    assert_eq!(items[0]["error"]["code"], INVALID_REQUEST);
    assert_eq!(items[1]["id"], "2");
    assert_eq!(
        items[1]["result"],
        json!({ "present": true, "params": null })
    );
    assert_eq!(items[2]["id"], "3");
    assert_eq!(
        items[2]["result"],
        json!({ "present": true, "params": { "ok": true } })
    );

    running.shutdown().await.unwrap();
}
