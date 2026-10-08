//! `kxed::extract::Valid` 在真实 HTTP 路由上校验请求体，失败返回 422、`validation_failed` 码、字段级错误与带规则 code 的 `violations`。
//! garde 的 derive 展开引用 `::garde`，应用像这里一样直接依赖同版本的 garde。

use kxed::extract::{Json, Valid};
use kxed::prelude::*;

#[derive(Deserialize, garde::Validate)]
struct Signup {
    #[garde(length(min = 3, max = 32))]
    username: String,
}

async fn signup(Valid(Json(body)): Valid<Json<Signup>>) -> String {
    body.username
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_route_validates_its_body_through_the_facade() {
    let running = App::new()
        .runtime_config(RuntimeConfig::ephemeral().expect("runtime config"))
        .routes(|router| {
            router.post("/signup", signup);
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
    running.shutdown().await.expect("shutdown");
}
