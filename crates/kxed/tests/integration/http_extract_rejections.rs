//! prelude 的 `Json`、`Query`、`Path` 与 `kxed::http::extract::Form` 解析失败与 `Valid<..>` 同一形状：带 `error` 码的 JSON 与固定状态码。

use kxed::http::extract::Form;
use kxed::prelude::*;

#[derive(Deserialize, Serialize)]
struct Echo {
    count: u32,
}

#[derive(Deserialize)]
struct Search {
    limit: u32,
}

async fn echo(Json(body): Json<Echo>) -> Json<Echo> {
    Json(body)
}

async fn item(Path(id): Path<u32>) -> String {
    id.to_string()
}

async fn search(Query(query): Query<Search>) -> String {
    query.limit.to_string()
}

async fn submit(Form(form): Form<Search>) -> String {
    form.limit.to_string()
}

async fn assert_rejected(response: reqwest::Response, status: u16, code: &str) {
    assert_eq!(response.status(), status);
    let content_type = response.headers()[reqwest::header::CONTENT_TYPE]
        .to_str()
        .unwrap()
        .to_owned();
    assert!(
        content_type.starts_with("application/json"),
        "{content_type}"
    );
    let body: serde_json::Value = response.json().await.expect("error body");
    assert_eq!(body["error"], code, "{body}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn extractor_rejections_are_json_with_an_error_code() {
    let running = App::new()
        .config(crate::ephemeral::config())
        .routes(|router| {
            router.post("/echo", echo);
            router.get("/items/{id}", item);
            router.get("/search", search);
            router.post("/submit", submit);
        })
        .start()
        .await
        .expect("start");
    let client = reqwest::Client::builder()
        .no_proxy()
        .build()
        .expect("client");
    let base = format!("http://{}", running.http_addr());
    let post = |body: serde_json::Value| client.post(format!("{base}/echo")).json(&body).send();

    let accepted = post(serde_json::json!({ "count": 3 }))
        .await
        .expect("valid");
    assert_eq!(accepted.status(), 200);
    let echoed: serde_json::Value = accepted.json().await.expect("echo body");
    assert_eq!(echoed["count"], 3);

    let wrong_type = post(serde_json::json!({ "count": "three" }))
        .await
        .expect("wrong type");
    assert_rejected(wrong_type, 400, "invalid_json").await;
    let syntax = client
        .post(format!("{base}/echo"))
        .header(reqwest::header::CONTENT_TYPE, "application/json")
        .body("{")
        .send()
        .await
        .expect("syntax error");
    assert_rejected(syntax, 400, "invalid_json").await;
    let form = |body: &'static str| {
        client
            .post(format!("{base}/submit"))
            .header(
                reqwest::header::CONTENT_TYPE,
                "application/x-www-form-urlencoded",
            )
            .body(body)
            .send()
    };
    let submitted = form("limit=4").await.expect("valid form");
    assert_eq!(submitted.status(), 200);
    assert_eq!(submitted.text().await.expect("form body"), "4");
    let bad_form = form("limit=many").await.expect("bad form");
    assert_rejected(bad_form, 400, "invalid_form").await;
    let no_content_type = client
        .post(format!("{base}/echo"))
        .body(r#"{"count":3}"#)
        .send()
        .await
        .expect("no content type");
    assert_rejected(no_content_type, 415, "unsupported_media_type").await;
    let bad_path = client
        .get(format!("{base}/items/abc"))
        .send()
        .await
        .expect("bad path");
    assert_rejected(bad_path, 400, "invalid_path").await;
    let bad_query = client
        .get(format!("{base}/search?limit=many"))
        .send()
        .await
        .expect("bad query");
    assert_rejected(bad_query, 400, "invalid_query").await;
    running.shutdown().await.expect("shutdown");
}
