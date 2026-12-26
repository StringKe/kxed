//! `TestResponse` 的断言：通过时可链式继续，失败时消息带状态码与响应体。

use super::panic_message;
use kxed::http::extract::Valid;
use kxed::http::response::Redirect;
use kxed::prelude::*;
use kxed::serde_json::{Value, json};
use kxed::testing::TestApp;

async fn create(Json(body): Json<Value>) -> Result<(StatusCode, Json<Value>), AppErr> {
    if body["name"] == "taken" {
        return Err(AppErr::conflict("the name is taken").with_code("order_taken"));
    }
    let order = json!({ "data": { "id": 1, "name": body["name"], "tags": ["new"] } });
    Ok((StatusCode::CREATED, Json(order)))
}

fn check_email(value: &str, _: &()) -> kxed::garde::Result {
    if value.contains('@') {
        Ok(())
    } else {
        Err(kxed::garde::Error::new("invalid email"))
    }
}

#[derive(Deserialize, Validate)]
struct ValidatedOrder {
    #[garde(custom(check_email))]
    email: String,
}

async fn validate_order(Valid(Json(body)): Valid<Json<ValidatedOrder>>) -> Json<Value> {
    Json(json!({ "email": body.email }))
}

async fn diagnose_code(Query(q): Query<std::collections::BTreeMap<String, String>>) -> AppErr {
    let status = q
        .get("status")
        .and_then(|s| s.parse::<u16>().ok())
        .and_then(|code| StatusCode::from_u16(code).ok())
        .unwrap_or(StatusCode::BAD_REQUEST);
    let mut err = AppErr::new(status, "simulated failure");
    if let Some(code) = q.get("code") {
        err = err.with_code(code.clone());
    }
    if status == StatusCode::TOO_MANY_REQUESTS {
        err = err.with_retry_after(std::time::Duration::from_secs(3));
    }
    err
}

async fn started() -> TestApp {
    let app = App::new().routes(|router| {
        router.post("/orders", create);
        router.post("/validated", validate_order);
        router.get("/diagnose", diagnose_code);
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

/// 换掉每次不同的字段后，响应体能直接交给 insta 的 JSON 快照。
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn redacted_body_is_stable_for_an_insta_snapshot() {
    let app = started().await;
    let created = app.post_json("/orders", &json!({ "name": "lamp" })).await;
    let redacted = created.json_redacted(&["/data/id"]);
    app.shutdown().await.unwrap();
    insta::assert_json_snapshot!(redacted, @r#"
    {
      "data": {
        "id": "[redacted]",
        "name": "lamp",
        "tags": [
          "new"
        ]
      }
    }
    "#);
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
    let unauth = app.get("/protected-missing").await;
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

    let diag = panic_message(|| {
        unauth.assert_status(200);
    });
    assert!(diag.contains("diagnosis:"), "{diag}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn fluent_helpers_and_status_diagnoses_cover_common_failures() {
    let app = started().await;
    let created = app.post_json("/orders", &json!({ "name": "lamp" })).await;
    let id: u64 = created
        .assert_success()
        .assert_header_present("content-type")
        .assert_no_header("x-nonexistent")
        .json_path("/data/id");
    assert_eq!(id, 1);
    assert_eq!(created.header("content-type"), Some("application/json"));

    let invalid = app
        .post_json("/validated", &json!({ "email": "not-an-email" }))
        .await;
    invalid.assert_validation_error("email");
    assert!(
        invalid
            .diagnosis()
            .unwrap_or_default()
            .contains("fields [email]"),
        "{:?}",
        invalid.diagnosis()
    );

    let wrong_media = app.post("/validated").body("{\"email\":\"a@b.co\"}").await;
    assert_eq!(wrong_media.status(), 415);
    assert!(
        wrong_media
            .diagnosis()
            .unwrap_or_default()
            .contains("Content-Type"),
        "{:?}",
        wrong_media.diagnosis()
    );

    let bad_json = app
        .post("/validated")
        .header("content-type", "application/json")
        .body("{bad")
        .await;
    assert_eq!(bad_json.status(), 400);
    assert!(
        bad_json
            .diagnosis()
            .unwrap_or_default()
            .contains("not valid JSON"),
        "{:?}",
        bad_json.diagnosis()
    );

    let cross_site = app
        .get("/diagnose")
        .query(&[("status", "403"), ("code", "rpc_cross_site_denied")])
        .await;
    assert!(
        cross_site
            .diagnosis()
            .unwrap_or_default()
            .contains("session_client")
    );

    let rate_limited = app
        .get("/diagnose")
        .query(&[("status", "429"), ("code", "rate_limited")])
        .await;
    assert!(
        rate_limited
            .diagnosis()
            .unwrap_or_default()
            .contains("retry-after: 3")
    );

    for bad_pointer_call in [
        panic_message(|| {
            let _: u64 = created.json_path("data/id");
        }),
        panic_message(|| {
            created.assert_json_path("data/id", 1);
        }),
        panic_message(|| {
            let _ = created.json_redacted(&["data/id"]);
        }),
    ] {
        assert!(
            bad_pointer_call.contains("JSON Pointer must start with '/' (try \"/data/id\")"),
            "{bad_pointer_call}"
        );
    }

    app.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn response_construction_failures_propagate_500_through_status_combinators() {
    use kxed::http::extract::Form;
    use kxed::http::response::AppendHeaders;
    use std::collections::BTreeMap;

    fn bad_json() -> Json<BTreeMap<(i32, i32), i32>> {
        Json(BTreeMap::from([((1, 2), 3)]))
    }
    fn bad_form() -> Form<BTreeMap<(i32, i32), i32>> {
        Form(BTreeMap::from([((1, 2), 3)]))
    }

    let app = TestApp::start(App::new().routes(|r| {
        r.get("/json-plain", || async { bad_json() });
        r.get("/json-created", || async {
            Ok::<_, AppErr>((StatusCode::CREATED, bad_json()))
        });
        r.get("/json-headers", || async {
            (StatusCode::CREATED, [("x-custom", "yes")], bad_json())
        });
        r.get("/form-created", || async {
            (StatusCode::CREATED, bad_form())
        });
        r.get("/bad-append-header", || async {
            (
                StatusCode::CREATED,
                AppendHeaders([("bad\nname", "v")]),
                "ok",
            )
        });
        r.get("/bad-array-header", || async {
            (StatusCode::CREATED, [("bad\nname", "v")], "ok")
        });
        r.get("/valid-created", || async {
            (StatusCode::CREATED, Json(json!({ "ok": true })))
        });
        r.get("/redirect", || async { Redirect::to("/next") });
        r.get("/redirect-override", || async {
            (StatusCode::FOUND, Redirect::to("/next"))
        });
        r.get("/business-conflict", || async {
            Err::<(StatusCode, Json<Value>), AppErr>(AppErr::conflict("already exists"))
        });
    }))
    .await
    .unwrap();

    for path in [
        "/json-plain",
        "/json-created",
        "/json-headers",
        "/form-created",
    ] {
        let res = app.get(path).await;
        assert_eq!(res.status(), StatusCode::INTERNAL_SERVER_ERROR, "{path}");
        assert!(res.text().contains("internal error"), "{path}");
        assert!(res.header("x-custom").is_none(), "{path}");
    }
    for path in ["/bad-append-header", "/bad-array-header"] {
        let res = app.get(path).await;
        assert_eq!(res.status(), StatusCode::INTERNAL_SERVER_ERROR, "{path}");
    }
    assert_eq!(
        app.get("/valid-created").await.status(),
        StatusCode::CREATED
    );
    let redir = app.get("/redirect").await;
    assert_eq!(redir.status(), StatusCode::SEE_OTHER);
    assert_eq!(redir.header("location"), Some("/next"));
    assert_eq!(
        app.get("/redirect-override").await.status(),
        StatusCode::FOUND
    );
    assert_eq!(
        app.get("/business-conflict").await.status(),
        StatusCode::CONFLICT
    );

    app.shutdown().await.unwrap();
}
