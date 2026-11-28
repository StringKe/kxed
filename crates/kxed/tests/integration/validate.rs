//! `kxed::http::extract::Valid` 配合 `kxed::prelude::Validate` 在真实 HTTP 路由上校验请求体，无需额外依赖 `garde`，未标注规则的字段自动跳过校验。

use kxed::http::extract::{Json, Valid};
use kxed::prelude::*;

#[derive(Deserialize, Validate)]
struct Signup {
    #[garde(length(min = 3, max = 32))]
    username: String,
    #[serde(default)]
    note: Option<String>,
}

async fn signup(Valid(Json(body)): Valid<Json<Signup>>) -> String {
    match body.note {
        Some(note) => format!("{}:{note}", body.username),
        None => body.username,
    }
}

#[derive(Deserialize, Validate)]
#[garde(transparent)]
struct Handle(Signup);

async fn handle_signup(Valid(Json(Handle(body))): Valid<Json<Handle>>) -> String {
    body.username
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_route_validates_its_body_through_the_facade() {
    let running = App::new()
        .config(crate::ephemeral::config())
        .routes(|router| {
            router.post("/signup", signup);
            router.post("/handle", handle_signup);
        })
        .start()
        .await
        .expect("start");
    let client = reqwest::Client::builder()
        .no_proxy()
        .build()
        .expect("client");
    let url = format!("http://{}/signup", running.http_addr());

    let accepted = client
        .post(&url)
        .json(&serde_json::json!({ "username": "alice" }))
        .send()
        .await
        .expect("valid request");
    assert_eq!(accepted.status(), 200);
    assert_eq!(accepted.text().await.unwrap(), "alice");

    let rejected = client
        .post(&url)
        .json(&serde_json::json!({ "username": "al" }))
        .send()
        .await
        .expect("invalid request");
    assert_eq!(rejected.status(), 422);
    let body: serde_json::Value = rejected.json().await.expect("error body");
    assert_eq!(body["error"], "validation_failed", "{body}");
    assert_eq!(
        body["fields"]["username"][0], "length is lower than 3",
        "{body}"
    );
    assert_eq!(body["violations"][0]["rule"], "length_min", "{body}");
    assert_eq!(body["violations"][0]["params"]["min"], "3", "{body}");

    let handle_url = format!("http://{}/handle", running.http_addr());
    let transparent_rejected = client
        .post(&handle_url)
        .json(&serde_json::json!({ "username": "x" }))
        .send()
        .await
        .expect("transparent invalid request");
    assert_eq!(transparent_rejected.status(), 422);
    let transparent_body: serde_json::Value = transparent_rejected.json().await.unwrap();
    assert_eq!(
        transparent_body["fields"]["username"][0], "length is lower than 3",
        "{transparent_body}"
    );
    running.shutdown().await.expect("shutdown");
}
