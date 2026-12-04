//! `with_accounts()` 的账户表只认带安全戳的 principal：`create_account` 造出的账户经 `acting_as` 通过认证，停用后同一客户端回到 401。

use kxed::plugins::auth::AuthPlugin;
use kxed::plugins::seaorm::SeaOrmPlugin;
use kxed::prelude::*;
use kxed::serde_json::json;
use kxed::testing::{config, TestApp};

async fn me(ctx: AppCtx) -> Result<String, AppErr> {
    let identity = ctx.require_identity().await?;
    Ok(ctx.accounts()?.current(&identity).await?.username)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn create_account_signs_in_through_acting_as() {
    let dir = tempfile::tempdir().unwrap();
    let url = format!(
        "sqlite://{}?mode=rwc",
        dir.path().join("accounts.sqlite").display()
    );
    let loader = config()
        .with_override("database.url", url)
        .unwrap()
        .with_override(
            "app.key",
            json!("ASdJc5G/2QMhR3mTse8JI0FnidPxHzlDYYfZ8xEvSWOB58kzEX9Zg+HHORNxr4njwScJU7Gf+cMhB1mzke/JIw=="),
        )
        .unwrap()
        .with_override("auth.password.hash_memory_kib", 8)
        .unwrap()
        .with_override("auth.password.hash_iterations", 1)
        .unwrap();
    let app = App::new()
        .config(loader)
        .plugin(SeaOrmPlugin::new())
        .plugin(AuthPlugin::new().with_accounts())
        .routes(|router| {
            router.get("/me", me);
        });
    let app = TestApp::start(app).await.unwrap();
    let alice = app.create_account("Alice", "correct horse battery").await;
    let user = app.acting_as(alice.clone()).await;
    let signed_in = user.get("/me").await;
    let accounts = app.accounts().unwrap();
    accounts
        .set_disabled(alice.subject.parse().unwrap(), true)
        .await
        .unwrap();
    let disabled = user.get("/me").await;
    app.shutdown().await.unwrap();
    signed_in.assert_status(200);
    assert_eq!(signed_in.text(), "alice");
    disabled.assert_status(401);
}
