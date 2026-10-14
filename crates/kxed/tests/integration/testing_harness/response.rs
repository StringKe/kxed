//! `TestResponse` 的断言：通过时可链式继续，失败时消息带状态码与响应体。

use super::panic_message;
use kxed::axum::response::Redirect;
use kxed::prelude::*;
use kxed::serde_json::{json, Value};
use kxed::testing::TestApp;

async fn create(Json(body): Json<Value>) -> Result<(StatusCode, Json<Value>), AppErr> {
    if body["name"] == "taken" {
        return Err(AppErr::conflict("the name is taken").with_code("order_taken"));
    }
    let order = json!({ "data": { "id": 1, "name": body["name"], "tags": ["new"] } });
    Ok((StatusCode::CREATED, Json(order)))
}

async fn started() -> TestApp {
    let app = App::new().routes(|router| {
        router.post("/orders", create);
        router.get("/plain", || async { "plain text" });
        router.get("/old", || async { Redirect::to("/plain") });
    });
    TestApp::start(app).await.unwrap()
}

#[derive(Deserialize, Debug, PartialEq)]
struct Created {
    data: Order,
}

#[derive(Deserialize, Debug, PartialEq)]
struct Order {
    id: u64,
    name: String,
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn passing_assertions_chain_and_read_the_cached_body() {
    let app = started().await;
    let created = app.post_json("/orders", &json!({ "name": "lamp" })).await;
    created
        .assert_status(201)
        .assert_header("content-type", "application/json")
        .assert_json(json!({ "data": { "name": "lamp", "tags": ["new"] } }))
        .assert_json_path("/data/id", 1);
    let decoded: Created = created.json();
    let redacted = created.json_redacted(&["/data/id"]);
    let conflict = app.post_json("/orders", &json!({ "name": "taken" })).await;
    let plain = app.get("/plain").await;
    let moved = app.get("/old").await;
    app.shutdown().await.unwrap();
    let order = Order {
        id: 1,
        name: "lamp".to_owned(),
    };
    assert_eq!(decoded, Created { data: order });
    assert_eq!(redacted["data"]["id"], "[redacted]");
    assert_eq!(redacted["data"]["name"], "lamp");
    conflict.assert_status(409).assert_error_code("order_taken");
    plain
        .assert_status(200)
        .assert_see("plain")
        .assert_dont_see("json");
    assert_eq!(plain.text(), "plain text");
    moved.assert_status(303).assert_redirect("/plain");
}

/// 看不到的文本、看得到的禁止文本与非重定向响应都 panic，消息带期望与状态码。
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn text_and_redirect_assertions_fail_with_the_expectation() {
    let app = started().await;
    let plain = app.get("/plain").await;
    let moved = app.get("/old").await;
    app.shutdown().await.unwrap();
    let unseen = panic_message(|| {
        plain.assert_see("missing words");
    });
    assert!(unseen.contains(r#"contain "missing words""#), "{unseen}");
    let seen = panic_message(|| {
        plain.assert_dont_see("plain");
    });
    assert!(seen.contains(r#"not to contain "plain""#), "{seen}");
    let not_redirect = panic_message(|| {
        plain.assert_redirect("/plain");
    });
    assert!(
        not_redirect.contains("found Location None"),
        "{not_redirect}"
    );
    assert!(not_redirect.contains("200"), "{not_redirect}");
    let elsewhere = panic_message(|| {
        moved.assert_redirect("/elsewhere");
    });
    assert!(
        elsewhere.contains(r#"found Location Some("/plain")"#),
        "{elsewhere}"
    );
}

/// 子集不符、pointer 不存在、错误码不符都 panic，消息里有状态码、出错位置与响应体。
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn failing_assertions_report_the_status_and_the_body() {
    let app = started().await;
    let created = app.post_json("/orders", &json!({ "name": "lamp" })).await;
    let conflict = app.post_json("/orders", &json!({ "name": "taken" })).await;
    app.shutdown().await.unwrap();
    let subset = panic_message(|| {
        created.assert_json(json!({ "data": { "name": "desk" } }));
    });
    assert!(subset.contains("at /data/name"), "{subset}");
    assert!(subset.contains("201"), "{subset}");
    assert!(subset.contains(r#""name":"lamp""#), "{subset}");
    let missing = panic_message(|| {
        created.assert_json_path("/data/owner", "ann");
    });
    assert!(
        missing.contains("/data/owner, which is absent"),
        "{missing}"
    );
    let length = panic_message(|| {
        created.assert_json(json!({ "data": { "tags": [] } }));
    });
    assert!(length.contains("at /data/tags"), "{length}");
    let code = panic_message(|| {
        conflict.assert_error_code("order_missing");
    });
    assert!(code.contains(r#"found Some("order_taken")"#), "{code}");
    assert!(code.contains("409"), "{code}");
    let status = panic_message(|| {
        conflict.assert_status(201);
    });
    assert!(status.contains("expected status 201"), "{status}");
    assert!(status.contains("the name is taken"), "{status}");
}
