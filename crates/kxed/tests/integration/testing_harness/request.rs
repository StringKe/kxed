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
    let authorization = headers
        .get(AUTHORIZATION)
        .and_then(|value| value.to_str().ok())
        .map(str::to_owned);
    Json(json!({ "query": query, "form": form, "authorization": authorization }))
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn query_form_and_basic_auth_reach_the_handler() {
    let app = App::new().routes(|router| {
        router.post("/login", login);
    });
    let app = TestApp::start(app).await.unwrap();
    let response = app
        .post("/login")
        .query(&[("next", "/orders")])
        .form(&[("username", "ann"), ("password", "secret")])
        .with_basic_auth("ann", "secret")
        .await;
    app.shutdown().await.unwrap();
    response.assert_status(200).assert_json(json!({
        "query": { "next": "/orders" },
        "form": { "username": "ann", "password": "secret" },
        "authorization": "Basic YW5uOnNlY3JldA==",
    }));
}
