use crate::support;
use kxed::serde_json::{json, Value};
use kxed::testing::{TestApp, TestClient};
use kxed_plugins::seaorm::audit::DateTimeUtc;

#[test]
fn public_http_pipeline_exercises_the_complete_local_stack() {
    kxed::tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .unwrap()
        .block_on(http_behavior());
}

async fn http_behavior() {
    let app = kxed_example_plugin_stack::build_app(support::ephemeral("test"));
    let app = TestApp::start(app).await.unwrap();

    app.get_json("/")
        .await
        .assert_status(200)
        .assert_json(json!({
            "name": "kxed plugin stack test",
            "environment": "test",
            "session_store": "process_local",
        }));

    let browser = app.session_client();
    for visits in [1, 2] {
        browser
            .get_json("/session")
            .await
            .assert_status(200)
            .assert_json_path("/visits", visits);
    }

    app.put_json("/cache/alice", &json!({ "value": "cached profile" }))
        .await
        .assert_status(200)
        .assert_json_path("/value", "cached profile");
    app.get_json("/cache/alice")
        .await
        .assert_status(200)
        .assert_json_path("/value", "cached profile");

    let database = app.get_json("/database").await;
    database.assert_status(200);
    assert_eq!(database.text(), "database ready\nreporting ready\n");

    app.get_json("/private").await.assert_status(401);
    let issued: Value = app
        .post_json("/token", &json!({}))
        .await
        .assert_status(200)
        .json();
    let user = app
        .client()
        .with_token(issued["access_token"].as_str().unwrap());
    user.get_json("/private")
        .await
        .assert_status(200)
        .assert_json(json!({ "subject": "1001", "tenant": "example" }));
    let admin = user.get("/private/admin").await;
    admin.assert_status(200);
    assert_eq!(admin.text(), "admin\n");

    audited_notes_record_the_requesting_user(&user).await;
    stale_edits_are_refused(&user).await;
    imports_are_all_or_nothing(&user).await;
    exports_are_limited_per_account(&app, &user).await;

    app.shutdown().await.unwrap();
}

/// 配额每分钟补 1 次、burst 2：前两次放行，第三次回 429，`Retry-After` 是分钟量级。
async fn exports_are_limited_per_account(app: &TestApp, user: &TestClient) {
    for _ in 0..2 {
        user.post("/private/notes/export").await.assert_status(202);
    }
    let limited = user.post("/private/notes/export").await;
    limited.assert_status(429).assert_error_code("rate_limited");
    let retry_after: u64 = limited
        .headers()
        .get("retry-after")
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.parse().ok())
        .expect("a 429 carries Retry-After in seconds");
    assert!(retry_after > 30, "{retry_after}");
    app.post_json("/private/notes/export", &json!({}))
        .await
        .assert_status(401);
}

#[test]
fn demo_token_issuer_stays_closed_outside_local_and_test() {
    kxed::tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .unwrap()
        .block_on(async {
            let loader = support::injected_secrets("staging");
            let app = kxed_example_plugin_stack::build_app(loader);
            let app = TestApp::start(app).await.unwrap();
            app.post_json("/token", &json!({})).await.assert_status(404);
            app.shutdown().await.unwrap();
        });
}

/// JWT 身份属于默认 guard `user`，subject `1001`；touch 的写入发生在 Task handler 里。
async fn audited_notes_record_the_requesting_user(user: &TestClient) {
    let demo_user = ("user".to_owned(), 1001);
    let created: Value = user
        .post_json("/private/notes", &json!({ "title": "release plan" }))
        .await
        .assert_status(201)
        .json();
    assert_eq!(stamp(&created, "created"), demo_user);
    assert_eq!(stamp(&created, "updated"), demo_user);
    assert_eq!(created["created_at"], created["updated_at"]);

    let path = format!("/private/notes/{}", created["id"].as_i64().unwrap());
    user.get_json(&path)
        .await
        .assert_status(200)
        .assert_json(&created);

    let touched: Value = user
        .post(&format!("{path}/touch"))
        .await
        .assert_status(200)
        .json();
    assert_eq!(stamp(&touched, "updated"), demo_user);
    assert!(timestamp(&touched["updated_at"]) > timestamp(&created["updated_at"]));
    assert_eq!(stamp(&touched, "created"), demo_user);
    assert_eq!(touched["created_at"], created["created_at"]);
}

/// 两人读到同一版本后先后提交：后到的 409 `database_version_conflict`，记录保持先提交的人写下的值。
async fn stale_edits_are_refused(user: &TestClient) {
    let created: Value = user
        .post_json("/private/notes", &json!({ "title": "draft" }))
        .await
        .assert_status(201)
        .json();
    assert_eq!(created["lock_version"], 0);
    let path = format!("/private/notes/{}", created["id"].as_i64().unwrap());
    let saved: Value = user
        .put_json(&path, &json!({ "title": "first", "lock_version": 0 }))
        .await
        .assert_status(200)
        .json();
    assert_eq!(
        (&saved["title"], &saved["lock_version"]),
        (&json!("first"), &json!(1))
    );
    user.put_json(&path, &json!({ "title": "second", "lock_version": 0 }))
        .await
        .assert_status(409)
        .assert_error_code("database_version_conflict");
    user.get_json(&path)
        .await
        .assert_status(200)
        .assert_json(&saved);
}

/// 整批导入在一个事务里：有一条标题不合格时 400，同批已写入的行一起回滚，回滚掉的下一个 id 读不到。
async fn imports_are_all_or_nothing(user: &TestClient) {
    let imported: Value = user
        .post_json(
            "/private/notes/import",
            &json!({ "titles": ["agenda", "minutes"] }),
        )
        .await
        .assert_status(201)
        .json();
    let ids: Vec<i64> = imported
        .as_array()
        .unwrap()
        .iter()
        .map(|note| note["id"].as_i64().unwrap())
        .collect();
    assert_eq!(ids.len(), 2);
    user.post_json(
        "/private/notes/import",
        &json!({ "titles": ["committed only with the batch", " "] }),
    )
    .await
    .assert_status(400);
    let next = format!("/private/notes/{}", ids[1] + 1);
    user.get_json(&next).await.assert_status(404);
}

fn stamp(note: &Value, prefix: &str) -> (String, i64) {
    let actor_type = note[format!("{prefix}_by_type").as_str()].as_str().unwrap();
    let actor_id = note[format!("{prefix}_by_id").as_str()].as_i64().unwrap();
    (actor_type.to_owned(), actor_id)
}

fn timestamp(value: &Value) -> DateTimeUtc {
    DateTimeUtc::from_unix_timestamp_nanos(
        ::time::OffsetDateTime::parse(
            value.as_str().unwrap(),
            &::time::format_description::well_known::Rfc3339,
        )
        .unwrap()
        .unix_timestamp_nanos(),
    )
    .unwrap()
}
