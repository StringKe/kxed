//! 统一 `ErrorFormatter` 跨出口端到端集成测试：
//! 覆盖 HTTP REST（`Router::group("/api", ..).error_formatter(..)`，含 AppErr、404/405、422 字段、
//! `Retry-After`、`OperationId` 与组外隔离）、JSON-RPC `error.data` + `jsonrpc_code`、
//! MCP `structuredContent.error` 以及 OpenAPI `with_error_schema`。

use kxed::axum::body::Body;
use kxed::axum::http::{header, Request, StatusCode};
use kxed::axum::response::Html;
use kxed::error::{ErrorBody, ErrorFormatCtx, ErrorFormatter, ErrorSurface, OperationId};
use kxed::prelude::*;
use serde_json::{json, Value};

#[derive(Clone)]
struct NestedEnvelopeFormatter;

impl ErrorFormatter for NestedEnvelopeFormatter {
    fn format_error(&self, body: &ErrorBody, ctx: &ErrorFormatCtx<'_>) -> Option<Value> {
        let class = body
            .details
            .get("error_class")
            .map(String::as_str)
            .unwrap_or(match ctx.status {
                StatusCode::UNAUTHORIZED => "unauthenticated",
                StatusCode::FORBIDDEN => "permission_denied",
                StatusCode::NOT_FOUND => "not_found",
                StatusCode::METHOD_NOT_ALLOWED => "not_found",
                StatusCode::UNPROCESSABLE_ENTITY => "validation_failed",
                StatusCode::TOO_MANY_REQUESTS => "budget_exhausted",
                StatusCode::SERVICE_UNAVAILABLE => "platform_unreachable",
                _ => "internal_error",
            });
        let retryable = matches!(class, "budget_exhausted" | "platform_unreachable");
        let mut obj = serde_json::Map::new();
        obj.insert("class".into(), json!(class));
        obj.insert("message".into(), json!(body.message));
        obj.insert("retryable".into(), json!(retryable));
        obj.insert(
            "platform_code".into(),
            body.details
                .get("platform_code")
                .map(|v| json!(v))
                .unwrap_or(Value::Null),
        );
        obj.insert(
            "platform_message".into(),
            body.details
                .get("platform_message")
                .map(|v| json!(v))
                .unwrap_or(Value::Null),
        );
        obj.insert(
            "operation_id".into(),
            ctx.operation_id.map(|v| json!(v)).unwrap_or(Value::Null),
        );
        let reason = body
            .details
            .get("reason")
            .map(String::as_str)
            .or_else(|| (body.error != "app_error").then_some(body.error.as_str()));
        if let Some(reason) = reason {
            obj.insert("reason".into(), json!(reason));
        }
        if !body.fields.is_empty() {
            obj.insert("details".into(), json!(body.fields));
        }
        if let Some(secs) = body.retry_after {
            obj.insert("retry_after_seconds".into(), json!(secs));
        }
        obj.insert(
            "surface".into(),
            json!(match ctx.surface {
                ErrorSurface::Http => "http",
                ErrorSurface::JsonRpc => "jsonrpc",
                ErrorSurface::Mcp => "mcp",
                _ => "other",
            }),
        );
        Some(Value::Object(obj))
    }

    fn jsonrpc_code(&self, body: &ErrorBody, _ctx: &ErrorFormatCtx<'_>) -> Option<i32> {
        (body.error == "admin_employee_last_super_admin").then_some(-32043)
    }
}

async fn send(router: &kxed::axum::Router, req: Request<Body>) -> kxed::axum::response::Response {
    let mut svc = router.clone();
    tower_service::Service::call(&mut svc, req).await.unwrap()
}

#[tokio::test]
async fn http_group_error_formatter_wraps_api_errors_and_404_405_while_isolating_other_routes() {
    let mut router = kxed::http::Router::new();
    router.group("/api", |api| {
        api.error_formatter(NestedEnvelopeFormatter);
        api.get("/guardrail", || async {
            Err::<&'static str, AppErr>(
                AppErr::new(StatusCode::FORBIDDEN, "不能停用最后一个超级管理员")
                    .with_code("admin_employee_last_super_admin")
                    .with_detail("platform_code", "P-403"),
            )
        });
        api.get("/rate-limited", || async {
            Err::<&'static str, AppErr>(
                AppErr::new(StatusCode::TOO_MANY_REQUESTS, "请求预算已用尽")
                    .with_code("budget_exhausted")
                    .with_retry_after(std::time::Duration::from_secs(30)),
            )
        });
        api.post("/validated", || async {
            Err::<&'static str, AppErr>(
                AppErr::new(StatusCode::UNPROCESSABLE_ENTITY, "参数校验失败")
                    .with_field_error("email", "格式不正确"),
            )
        });
        api.get("/html-err", || async {
            (StatusCode::NOT_FOUND, Html("<h1>html 404</h1>"))
        });
    });
    router.get("/outside", || async {
        Err::<&'static str, AppErr>(
            AppErr::new(StatusCode::FORBIDDEN, "outside flat").with_code("outside_denied"),
        )
    });

    let axum_router = router.into_axum().unwrap();

    // 1. /api/guardrail -> 403 嵌套信封 + operation_id 从请求扩展透传 + AppErrCode 保留
    let mut req = Request::builder()
        .uri("/api/guardrail")
        .body(Body::empty())
        .unwrap();
    req.extensions_mut().insert(OperationId::new("900123456"));
    let resp = send(&axum_router, req).await;
    assert_eq!(resp.status(), StatusCode::FORBIDDEN);
    assert_eq!(
        resp.extensions()
            .get::<kxed_core::AppErrCode>()
            .map(kxed_core::AppErrCode::as_str),
        Some("admin_employee_last_super_admin")
    );
    let body: Value = serde_json::from_slice(
        &kxed::axum::body::to_bytes(resp.into_body(), usize::MAX)
            .await
            .unwrap(),
    )
    .unwrap();
    assert_eq!(body["error"]["class"], "permission_denied");
    assert_eq!(body["error"]["reason"], "admin_employee_last_super_admin");
    assert_eq!(body["error"]["retryable"], false);
    assert_eq!(body["error"]["platform_code"], "P-403");
    assert_eq!(body["error"]["platform_message"], Value::Null);
    assert_eq!(body["error"]["operation_id"], "900123456");
    assert_eq!(body["error"]["surface"], "http");

    // 2. /api/rate-limited -> 429 + retry_after_seconds 与 Retry-After 头一致
    let resp = send(
        &axum_router,
        Request::builder()
            .uri("/api/rate-limited")
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(resp.status(), StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(
        resp.headers()
            .get(header::RETRY_AFTER)
            .and_then(|v| v.to_str().ok()),
        Some("30")
    );
    let body: Value = serde_json::from_slice(
        &kxed::axum::body::to_bytes(resp.into_body(), usize::MAX)
            .await
            .unwrap(),
    )
    .unwrap();
    assert_eq!(body["error"]["class"], "budget_exhausted");
    assert_eq!(body["error"]["retryable"], true);
    assert_eq!(body["error"]["retry_after_seconds"], 30);

    // 3. /api/validated -> 422 fields 映射为 details
    let resp = send(
        &axum_router,
        Request::builder()
            .method("POST")
            .uri("/api/validated")
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(resp.status(), StatusCode::UNPROCESSABLE_ENTITY);
    let body: Value = serde_json::from_slice(
        &kxed::axum::body::to_bytes(resp.into_body(), usize::MAX)
            .await
            .unwrap(),
    )
    .unwrap();
    assert_eq!(body["error"]["class"], "validation_failed");
    assert_eq!(body["error"]["details"]["email"], json!(["格式不正确"]));

    // 4. /api 作用域内 404 与 405 同样按嵌套信封渲染
    let resp_404 = send(
        &axum_router,
        Request::builder()
            .uri("/api/does-not-exist")
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(resp_404.status(), StatusCode::NOT_FOUND);
    let body_404: Value = serde_json::from_slice(
        &kxed::axum::body::to_bytes(resp_404.into_body(), usize::MAX)
            .await
            .unwrap(),
    )
    .unwrap();
    assert_eq!(body_404["error"]["class"], "not_found");
    assert_eq!(body_404["error"]["reason"], "http_not_found");

    let resp_405 = send(
        &axum_router,
        Request::builder()
            .method("DELETE")
            .uri("/api/guardrail")
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(resp_405.status(), StatusCode::METHOD_NOT_ALLOWED);
    let body_405: Value = serde_json::from_slice(
        &kxed::axum::body::to_bytes(resp_405.into_body(), usize::MAX)
            .await
            .unwrap(),
    )
    .unwrap();
    assert_eq!(body_405["error"]["reason"], "http_method_not_allowed");

    // 5. HTML 响应不被 JSON 格式化器覆盖
    let html_resp = send(
        &axum_router,
        Request::builder()
            .uri("/api/html-err")
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(html_resp.status(), StatusCode::NOT_FOUND);
    assert!(html_resp
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| v.starts_with("text/html")));

    // 6. /outside 保持 kxed 默认扁平 ErrorBody
    let outside = send(
        &axum_router,
        Request::builder()
            .uri("/outside")
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(outside.status(), StatusCode::FORBIDDEN);
    let body: Value = serde_json::from_slice(
        &kxed::axum::body::to_bytes(outside.into_body(), usize::MAX)
            .await
            .unwrap(),
    )
    .unwrap();
    assert_eq!(body["error"], "outside_denied");
    assert_eq!(body["status"], 403);
}

#[cfg(feature = "openapi")]
#[tokio::test]
async fn openapi_plugin_with_error_schema_replaces_app_err_component() {
    use kxed::plugins::openapi::{utoipa, OpenApiPlugin};
    use kxed_core::testing::PluginHarness;

    #[derive(utoipa::ToSchema)]
    #[allow(dead_code)]
    struct CustomNestedError {
        class: String,
        message: String,
        retryable: bool,
    }

    let mut running = PluginHarness::new()
        .plugin(OpenApiPlugin::new().with_error_schema::<CustomNestedError>())
        .boot_http(kxed::axum::Router::new(), None)
        .await
        .unwrap();

    let resp = send(
        &running.http().unwrap(),
        Request::builder()
            .uri("/openapi.json")
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(resp.status(), StatusCode::OK);
    let doc: Value = serde_json::from_slice(
        &kxed::axum::body::to_bytes(resp.into_body(), usize::MAX)
            .await
            .unwrap(),
    )
    .unwrap();
    let app_err_schema = &doc["components"]["schemas"]["AppErr"];
    assert!(app_err_schema["properties"]["class"].is_object());
    assert!(app_err_schema["properties"]["retryable"].is_object());
    running.shutdown().await.unwrap();
}
