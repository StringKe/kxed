//! 经应用的真实 router 与认证中间件：`auth.toml` 只放行自助注册，邀请接口仍要求登录。

use crate::{build_app, invite, signup};
use kxed::prelude::*;
use kxed::serde_json::json;
use kxed::testing::TestApp;

const TOTP_KEY: &str = "000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f";

#[test]
fn signup_is_anonymous_and_invite_requires_sign_in() {
    let directory = tempfile::tempdir().unwrap();
    let sqlite = |name: &str| {
        format!(
            "sqlite://{}?mode=rwc",
            directory.path().join(name).display()
        )
    };
    let loader = ConfigLoader::new()
        .root(env!("CARGO_MANIFEST_DIR"))
        .environment("local")
        .unwrap()
        .read_dotenv(false)
        .read_process_environment(false);
    let loader = kxed::testing::ephemeral(loader)
        .with_override("database.url", sqlite("fly.sqlite"))
        .unwrap()
        .with_override("fly.accounts.totp_key", TOTP_KEY)
        .unwrap();
    let runtime = kxed::tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .unwrap();
    runtime.block_on(async {
        let app = TestApp::start(build_app(loader).unwrap()).await.unwrap();
        let account = json!({"username": "erin", "password": "signup-test-password"});
        let created = app.post_json(signup::ROUTE, &account).await;
        created.assert_status(201);
        assert!(created.text().parse::<i64>().is_ok(), "{}", created.text());

        let path = invite::ROUTE.replace("{tenant}", "acme");
        let body = json!({"username": "erin", "role": "member"});
        app.post_json(&path, &body)
            .await
            .assert_status(401)
            .assert_error_code("unauthorized");
        app.shutdown().await.unwrap();
    });
}
