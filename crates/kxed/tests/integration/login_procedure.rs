//! `auth.login` 是内置 procedure，与 HTTP 的 `/login` 同一套账户服务。

use kxed::plugins::auth::AuthPlugin;
use kxed::plugins::seaorm::SeaOrmPlugin;
use kxed::prelude::*;
use kxed::serde_json::json;
use kxed::testing::{config, TestApp};

async fn start() -> (TestApp, tempfile::TempDir) {
    let dir = tempfile::tempdir().unwrap();
    let url = format!(
        "sqlite://{}?mode=rwc",
        dir.path().join("login.sqlite").display()
    );
    let loader = config()
        .with_override("database.url", url)
        .unwrap()
        .with_override("app.key", json!(format!("{}==", "A".repeat(86))))
        .unwrap()
        .with_override("auth.password.hash_memory_kib", 8)
        .unwrap()
        .with_override("auth.password.hash_iterations", 1)
        .unwrap();
    let app = TestApp::start(
        App::new()
            .config(loader)
            .plugin(SeaOrmPlugin::new())
            .plugin(AuthPlugin::new().with_accounts()),
    )
    .await
    .expect("start");
    (app, dir)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_login_procedure_issues_a_token() {
    let (app, _dir) = start().await;
    app.create_account("Alice", "correct horse battery").await;

    let reply: serde_json::Value = app
        .post_json(
            "/_rpc/auth.login",
            &json!({ "username": "alice", "password": "correct horse battery" }),
        )
        .await
        .assert_status(200)
        .json();

    assert!(
        reply["token"]
            .as_str()
            .is_some_and(|token| !token.is_empty()),
        "{reply}"
    );
    assert!(reply["two_factor"].is_null(), "{reply}");
    app.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_wrong_password_is_rejected() {
    let (app, _dir) = start().await;
    app.create_account("Alice", "correct horse battery").await;

    app.post_json(
        "/_rpc/auth.login",
        &json!({ "username": "alice", "password": "wrong password" }),
    )
    .await
    .assert_status(401);

    app.shutdown().await.unwrap();
}
