//! 经应用的真实 router、认证中间件与限流器：`auth.toml` 只放行自助注册，邀请接口要求登录，收窄了 abilities 的 token 不能代登录者写入。

use crate::{build_app, invite, seed, signup};
use kxed::config::SecretString;
use kxed::plugins::auth::{LoginOptions, LoginStep};
use kxed::plugins::livecell::Viewer;
use kxed::prelude::*;
use kxed::serde_json::json;
use kxed::testing::TestApp;

const TOTP_KEY: &str = "000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f";
const PASSWORD: &str = "fly-tenant-route-password";

#[test]
fn signup_is_anonymous_and_rate_limited_and_invite_needs_a_full_sign_in() {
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
        let ctx = AsRef::<AppCtx>::as_ref(&*app).clone();
        let accounts = ctx.fly_accounts().unwrap();
        seed::demo_accounts(accounts.admin().unwrap(), PASSWORD)
            .await
            .unwrap();

        // 每个来源最多攒 3 次，占用的用户名与太短的密码也计数，第 4 次是 429。
        let account = json!({"username": "erin", "password": "signup-test-password"});
        let created = app.post_json(signup::ROUTE, &account).await;
        created.assert_status(201);
        let erin: i64 = created.text().parse().unwrap();
        app.post_json(signup::ROUTE, &account)
            .await
            .assert_status(409)
            .assert_error_code("username_taken");
        let short = json!({"username": "zoe", "password": "short"});
        app.post_json(signup::ROUTE, &short)
            .await
            .assert_status(422)
            .assert_error_code("password_too_short");
        let frank = json!({"username": "frank", "password": "signup-test-password"});
        let limited = app.post_json(signup::ROUTE, &frank).await;
        limited.assert_status(429).assert_error_code("rate_limited");
        assert!(limited.headers().contains_key("retry-after"));

        let acme = invite::ROUTE.replace("{tenant}", "acme");
        let globex = invite::ROUTE.replace("{tenant}", "globex");
        let body = json!({"username": "erin", "role": "member"});
        app.post_json(&acme, &body)
            .await
            .assert_status(401)
            .assert_error_code("unauthorized");

        let two_factor = ctx.fly_two_factor().unwrap();
        let login = two_factor.login("alice", SecretString::from(PASSWORD), Some("acme"));
        let Ok(LoginStep::Authenticated(alice)) = login.await else {
            panic!("alice signs in with the password alone");
        };
        let erin_in_acme = Viewer::authenticated(erin.to_string())
            .with_guard(two_factor.guard().as_str())
            .with_tenant("acme");
        let options = LoginOptions {
            abilities: vec!["orders:read".to_owned()],
            ..LoginOptions::default()
        };
        let sessions = two_factor.auth_sessions();
        let narrowed = sessions.issue_token(alice.clone(), options).await;
        let narrowed = narrowed.unwrap();
        let reader = app.client().with_token(narrowed.token.expose_secret());
        reader
            .post_json(&acme, &body)
            .await
            .assert_status(403)
            .assert_error_code("fly_account_denied");
        assert_eq!(accounts.member_role_of(&erin_in_acme).await.unwrap(), None);

        let manager = app.acting_as(alice).await;
        manager
            .post_json(&globex, &body)
            .await
            .assert_status(403)
            .assert_error_code("fly_account_denied");
        manager.post_json(&acme, &body).await.assert_status(204);
        let role = accounts.member_role_of(&erin_in_acme).await.unwrap();
        assert_eq!(role.as_deref(), Some("member"));
        app.shutdown().await.unwrap();
    });
}
