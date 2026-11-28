//! `TestRequest` 的请求选项与出站 `HttpRequest` 同名同参：查询串、表单与 basic auth 原样到达 handler。

use kxed::axum::http::{header::AUTHORIZATION, HeaderMap};
use kxed::prelude::*;
use kxed::serde_json::{json, Value};
use kxed::testing::TestApp;
use std::collections::BTreeMap;

type Fields = BTreeMap<String, String>;

async fn login(
    headers: HeaderMap,
    Query(query): Query<Fields>,
    Form(form): Form<Fields>,
) -> Json<Value> {
    let header_str = |name: &str| {
        headers
            .get(name)
            .and_then(|value| value.to_str().ok())
            .map(str::to_owned)
    };
    Json(json!({
        "query": query,
        "form": form,
        "authorization": header_str(AUTHORIZATION.as_str()),
        "idempotency": header_str("idempotency-key"),
        "lang": header_str("accept-language"),
    }))
}

async fn echo_json(headers: HeaderMap, Json(body): Json<Value>) -> Json<Value> {
    let header_str = |name: &str| {
        headers
            .get(name)
            .and_then(|value| value.to_str().ok())
            .map(str::to_owned)
    };
    Json(json!({
        "authorization": header_str(AUTHORIZATION.as_str()),
        "content_type": header_str("content-type"),
        "body": body,
    }))
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn query_form_and_basic_auth_reach_the_handler() {
    let app = App::new().routes(|router| {
        router.post("/login", login);
        router.post("/echo-json", echo_json);
    });
    let app = TestApp::start(app).await.unwrap();
    let client = app.client().with_header("accept-language", "zh-CN");
    let response = client
        .post("/login")
        .query(&[("next", "/orders")])
        .form(&[("username", "ann"), ("password", "secret")])
        .with_basic_auth("ann", "secret")
        .idempotency_key("idem-1")
        .await;
    let overridden = client
        .post("/login")
        .header("accept-language", "en-US")
        .form(&[("username", "ann")])
        .await;
    let auth_and_ct_client = app
        .client()
        .with_header("authorization", "Custom fallback")
        .with_header("content-type", "text/plain");
    let json_override = auth_and_ct_client
        .post("/echo-json")
        .with_token("per-request-token")
        .json(&json!({ "ok": true }))
        .await;
    app.shutdown().await.unwrap();
    response.assert_success().assert_json(json!({
        "query": { "next": "/orders" },
        "form": { "username": "ann", "password": "secret" },
        "authorization": "Basic YW5uOnNlY3JldA==",
        "idempotency": "idem-1",
        "lang": "zh-CN",
    }));
    overridden
        .assert_success()
        .assert_json_path("/lang", "en-US");
    json_override.assert_success().assert_json(json!({
        "authorization": "Bearer per-request-token",
        "content_type": "application/json",
        "body": { "ok": true },
    }));
}
