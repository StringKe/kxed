#[path = "support/http_client.rs"]
mod http_client;
mod support;

use http_client::request;
use kxed::prelude::*;

#[test]
fn public_http_pipeline_exercises_the_complete_local_stack() {
    kxed::tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .unwrap()
        .block_on(http_behavior());
}

async fn http_behavior() {
    let config = RuntimeConfig::from_repository(support::repository("test", true)).unwrap();
    let running = kxed_example_plugin_stack::build_app(config)
        .unwrap()
        .start()
        .await
        .unwrap();
    let address = running.http_addr();

    let response = request(address, "GET", "/", "", &[]).await;
    assert_eq!(response.status, 200);
    assert_eq!(response.json()["name"], "kxed plugin stack test");
    assert_eq!(response.json()["environment"], "test");
    assert_eq!(response.json()["resources"], "local");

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
    assert_eq!(allowed.json()["subject"], "alice");
    assert_eq!(allowed.json()["tenant"], "example");

    running.shutdown().await.unwrap();
}
