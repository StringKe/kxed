use crate::support;
use crate::support::http_client::request;
use kxed::serde_json::Value;
use kxed_plugin_seaorm::audit::DateTimeUtc;
use std::net::SocketAddr;

#[test]
fn public_http_pipeline_exercises_the_complete_local_stack() {
    kxed::tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .unwrap()
        .block_on(http_behavior());
}

async fn http_behavior() {
    let running = kxed_example_plugin_stack::build_app(support::ephemeral("test"))
        .start()
        .await
        .unwrap();
    let address = running.http_addr();

    let response = request(address, "GET", "/", "", &[]).await;
    assert_eq!(response.status, 200);
    assert_eq!(response.json()["name"], "kxed plugin stack test");
    assert_eq!(response.json()["environment"], "test");
    assert_eq!(response.json()["session_store"], "process_local");

    let first = request(address, "GET", "/session", "", &[]).await;
    assert_eq!(first.status, 200);
    assert_eq!(first.json()["visits"], 1);
    let cookie = first.cookie();
    let second = request(
        address,
        "GET",
        "/session",
        "",
        &[("Cookie", cookie.as_str())],
    )
    .await;
    assert_eq!(second.status, 200);
    assert_eq!(second.json()["visits"], 2);

    let stored = request(
        address,
        "PUT",
        "/cache/alice",
        r#"{"value":"cached profile"}"#,
        &[("Content-Type", "application/json")],
    )
    .await;
    assert_eq!(stored.status, 200);
    assert_eq!(stored.json()["value"], "cached profile");
    let loaded = request(address, "GET", "/cache/alice", "", &[]).await;
    assert_eq!(loaded.status, 200);
    assert_eq!(loaded.json()["value"], "cached profile");

    let database = request(address, "GET", "/database", "", &[]).await;
    assert_eq!(database.status, 200);
    assert_eq!(database.body, "database ready\n");

    let denied = request(address, "GET", "/private", "", &[]).await;
    assert_eq!(denied.status, 401);
    let issued = request(address, "POST", "/token", "", &[]).await;
    assert_eq!(issued.status, 200);
    let token = issued.json()["access_token"].as_str().unwrap().to_owned();
    let bearer = format!("Bearer {token}");
    let allowed = request(
        address,
        "GET",
        "/private",
        "",
        &[("Authorization", bearer.as_str())],
    )
    .await;
    assert_eq!(allowed.status, 200);
    assert_eq!(allowed.json()["subject"], "1001");
    assert_eq!(allowed.json()["tenant"], "example");
    let admin = request(
        address,
        "GET",
        "/private/admin",
        "",
        &[("Authorization", bearer.as_str())],
    )
    .await;
    assert_eq!(admin.status, 200);
    assert_eq!(admin.body, "admin\n");

    audited_notes_record_the_requesting_user(address, &bearer).await;
    exports_are_limited_per_account(address, &bearer).await;

    running.shutdown().await.unwrap();
}

/// 配额每分钟补 1 次、burst 2：前两次放行，第三次回 429，`Retry-After` 是分钟量级。
async fn exports_are_limited_per_account(address: SocketAddr, bearer: &str) {
    let headers = [("Authorization", bearer)];
    let export = || request(address, "POST", "/private/notes/export", "", &headers);
    for _ in 0..2 {
        let accepted = export().await;
        assert_eq!(accepted.status, 202, "{}", accepted.body);
    }
    let limited = export().await;
    assert_eq!(limited.status, 429, "{}", limited.body);
    assert_eq!(limited.json()["error"], "rate_limited");
    let retry_after: u64 = limited
        .headers
        .get("retry-after")
        .and_then(|value| value.parse().ok())
        .expect("a 429 carries Retry-After in seconds");
    assert!(retry_after > 30, "{retry_after}");
    let anonymous = request(address, "POST", "/private/notes/export", "", &[]).await;
    assert_eq!(anonymous.status, 401);
}

#[test]
fn demo_token_issuer_stays_closed_outside_local_and_test() {
    kxed::tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .unwrap()
        .block_on(async {
            let loader = support::injected_secrets("staging");
            let running = kxed_example_plugin_stack::build_app(loader)
                .start()
                .await
                .unwrap();
            let issued = request(running.http_addr(), "POST", "/token", "", &[]).await;
            assert_eq!(issued.status, 404, "{}", issued.body);
            running.shutdown().await.unwrap();
        });
}

/// JWT 身份属于默认 guard `user`，subject `1001`；touch 的写入发生在 Task handler 里。
async fn audited_notes_record_the_requesting_user(address: SocketAddr, bearer: &str) {
    let demo_user = ("user".to_owned(), 1001);
    let created = request(
        address,
        "POST",
        "/private/notes",
        r#"{"title":"release plan"}"#,
        &[
            ("Authorization", bearer),
            ("Content-Type", "application/json"),
        ],
    )
    .await;
    assert_eq!(created.status, 201, "{}", created.body);
    let created = created.json();
    assert_eq!(stamp(&created, "created"), demo_user);
    assert_eq!(stamp(&created, "updated"), demo_user);
    assert_eq!(created["created_at"], created["updated_at"]);

    let path = format!("/private/notes/{}", created["id"].as_i64().unwrap());
    let stored = request(address, "GET", &path, "", &[("Authorization", bearer)]).await;
    assert_eq!(stored.status, 200);
    assert_eq!(stored.json(), created);

    let touch = format!("{path}/touch");
    let touched = request(address, "POST", &touch, "", &[("Authorization", bearer)]).await;
    assert_eq!(touched.status, 200, "{}", touched.body);
    let touched = touched.json();
    assert_eq!(stamp(&touched, "updated"), demo_user);
    assert!(timestamp(&touched["updated_at"]) > timestamp(&created["updated_at"]));
    assert_eq!(stamp(&touched, "created"), demo_user);
    assert_eq!(touched["created_at"], created["created_at"]);
}

fn stamp(note: &Value, prefix: &str) -> (String, i64) {
    let actor_type = note[format!("{prefix}_by_type").as_str()].as_str().unwrap();
    let actor_id = note[format!("{prefix}_by_id").as_str()].as_i64().unwrap();
    (actor_type.to_owned(), actor_id)
}

fn timestamp(value: &Value) -> DateTimeUtc {
    value.as_str().unwrap().parse().unwrap()
}
