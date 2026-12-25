//! 经应用的真实 router、认证中间件与限流器验证登录页资产、自助注册和登录。邀请接口要求登录，收窄了 abilities 的 token 不能代登录者写入。

use crate::{build_app, invite, login, notice, seed, signup};
use kxed::config::SecretString;
use kxed::plugins::auth::{LoginOptions, LoginStep, TOTP_STEP_SECONDS, TotpSecret};
use kxed::plugins::livecell::Viewer;
use kxed::prelude::*;
use kxed::serde_json::{Value, json};
use kxed::testing::TestApp;
use std::path::Path;

mod browser;
mod impersonation;

const TOTP_KEY: &str = "000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f";
const PASSWORD: &str = "fly-tenant-route-password";

pub(crate) fn loader(directory: &Path) -> ConfigLoader {
    let url = format!(
        "sqlite://{}?mode=rwc",
        directory.join("fly.sqlite").display()
    );
    let loader = ConfigLoader::new()
        .root(env!("CARGO_MANIFEST_DIR"))
        .environment("local")
        .unwrap()
        .read_dotenv(false)
        .read_process_environment(false);
    kxed::testing::ephemeral(loader)
        .with_override("database.url", url)
        .unwrap()
        .with_override("fly.accounts.totp_key", TOTP_KEY)
        .unwrap()
        .with_override(
            "app.key",
            "ASdJc5G/2QMhR3mTse8JI0FnidPxHzlDYYfZ8xEvSWOB58kzEX9Zg+HHORNxr4njwScJU7Gf+cMhB1mzke/JIw==",
        )
        .unwrap()
}

pub(crate) fn runtime() -> kxed::tokio::runtime::Runtime {
    kxed::tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .unwrap()
}

#[test]
fn the_business_admin_role_does_not_allow_invitations_in_operations() {
    let directory = tempfile::tempdir().unwrap();
    runtime().block_on(async {
        let app = TestApp::start(build_app(loader(directory.path())).unwrap())
            .await
            .unwrap();
        let ctx = app.app().clone();
        let accounts = ctx.fly_accounts().unwrap();
        let admin = accounts.admin().unwrap();
        seed::demo_accounts(admin, PASSWORD).await.unwrap();
        let ops = seed::OPERATIONS;
        let olivia = admin.require_user_id("olivia").await.unwrap();
        let bob = admin.require_user_id("bob").await.unwrap();
        admin
            .update_member_in_tenant(olivia, ops, crate::roles::ADMIN)
            .await
            .unwrap();
        let two_factor = ctx.fly_two_factor().unwrap();
        let login = two_factor.login("olivia", SecretString::from(PASSWORD), Some(ops));
        let Ok(LoginStep::Authenticated(operator)) = login.await else {
            panic!("expected a signed-in operations member");
        };
        let client = app.acting_as(operator).await;
        let path = invite::ROUTE.replace("{tenant}", ops);
        for role in crate::roles::BUSINESS_ROLES {
            client
                .post_json(&path, &json!({"username": "bob", "role": role}))
                .await
                .assert_status(403)
                .assert_error_code("fly_account_denied");
            assert_eq!(admin.find_role_in_tenant(bob, ops).await.unwrap(), None);
        }
        app.shutdown().await.unwrap();
    });
}

#[test]
fn signup_is_anonymous_signs_in_and_rate_limited_and_invite_needs_a_full_sign_in() {
    let directory = tempfile::tempdir().unwrap();
    let loader = loader(directory.path());
    runtime().block_on(async {
        let app = TestApp::start(build_app(loader).unwrap()).await.unwrap();
        let ctx = app.app().clone();
        let accounts = ctx.fly_accounts().unwrap();
        seed::demo_accounts(accounts.admin().unwrap(), PASSWORD)
            .await
            .unwrap();

        // 注册成功后这个 session 已登录；注册与登录占同一份来源额度，成功、占用的用户名、太短的密码与不合规的用户名都计数，满额是 429。
        let visitor = app.session_client();
        let account = json!({"username": "erin", "password": "signup-test-password"});
        let created = visitor.post_json(signup::ROUTE, &account).await;
        created.assert_status(201);
        let erin: i64 = created.text().parse().unwrap();
        visitor.get("/account/profile").await.assert_status(200);
        let stranger = app.session_client().get("/account/profile").await;
        assert_ne!(
            stranger.status(),
            200,
            "only the signed-up session is signed in"
        );
        app.post_json(signup::ROUTE, &account)
            .await
            .assert_status(409)
            .assert_error_code("username_taken");
        let short = json!({"username": "zoe", "password": "short"});
        app.post_json(signup::ROUTE, &short)
            .await
            .assert_status(422)
            .assert_error_code("password_too_short");
        for i in 3..60 {
            let invalid =
                json!({"username": format!("bell{i}\u{7}"), "password": "signup-test-password"});
            app.post_json(signup::ROUTE, &invalid)
                .await
                .assert_status(422)
                .assert_error_code("fly_invalid_name");
        }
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
        let notice = json!({"message": "Export ready"});
        app.post_json(notice::ROUTE, &notice)
            .await
            .assert_status(401)
            .assert_error_code("unauthorized");
        manager
            .post_json(notice::ROUTE, &notice)
            .await
            .assert_status(204);
        let role = accounts.member_role_of(&erin_in_acme).await.unwrap();
        assert_eq!(role.as_deref(), Some("member"));
        app.shutdown().await.unwrap();
    });
}

#[test]
fn sign_in_assets_load_before_authentication() {
    let directory = tempfile::tempdir().unwrap();
    let loader = loader(directory.path());
    runtime().block_on(async {
        let app = TestApp::start(build_app(loader).unwrap()).await.unwrap();
        let page = app.get("/account/login").await;
        page.assert_status(200);
        let html = page.text();
        let mut theme = false;
        let mut stylesheet = false;
        for url in html
            .split('"')
            .filter(|url| url.starts_with("/_livecell/assets/"))
        {
            let response = app.get(url).await;
            response.assert_status(200);
            assert!(!response.text().is_empty());
            let mime = response.headers()["content-type"].to_str().unwrap();
            if url.ends_with("/theme.js") {
                assert!(mime.contains("javascript"));
                theme = true;
            } else if url.ends_with(".css") {
                assert!(mime.starts_with("text/css"));
                stylesheet = true;
            }
        }
        assert!(theme && stylesheet);
        app.get("/_livecell/assets/missing.css")
            .await
            .assert_status(404);
        app.post_json("/_livecell", &json!({}))
            .await
            .assert_status(401);
        app.shutdown().await.unwrap();
    });
}

/// 浏览器在登录页之前就会自动请求 `/favicon.ico`；未登录时直接返回 200 图标，不是 401，也不落进根路径 Panel 的详情页。
#[test]
fn the_favicon_request_is_not_behind_sign_in() {
    let directory = tempfile::tempdir().unwrap();
    let loader = loader(directory.path());
    runtime().block_on(async {
        let app = TestApp::start(build_app(loader).unwrap()).await.unwrap();
        let response = app.get("/favicon.ico").await;
        response.assert_status(200);
        assert_eq!(
            response
                .headers()
                .get("content-type")
                .and_then(|value| value.to_str().ok()),
            Some("image/x-icon")
        );
        app.shutdown().await.unwrap();
    });
}

/// 没启用 TOTP 的 alice 在密码一步就拿到 token，启用了的 dave 先拿 challenge、再用 TOTP 码换 token；凭据不符 401。
/// 签出的是完整范围的 token，alice 带着它调邀请接口照常写入。
#[test]
fn json_login_issues_a_token_directly_or_after_the_totp_step() {
    let directory = tempfile::tempdir().unwrap();
    let loader = loader(directory.path());
    runtime().block_on(async {
        let app = TestApp::start(build_app(loader).unwrap()).await.unwrap();
        let ctx = app.app().clone();
        let accounts = ctx.fly_accounts().unwrap();
        seed::demo_accounts(accounts.admin().unwrap(), PASSWORD)
            .await
            .unwrap();
        let credentials = |username: &str, password: &str| {
            json!({"username": username, "password": password, "tenant": "acme"})
        };

        app.post_json(login::ROUTE, &credentials("alice", "not-the-password"))
            .await
            .assert_status(401)
            .assert_error_code("invalid_credentials");
        let alice = app.post_json(login::ROUTE, &credentials("alice", PASSWORD)).await;
        alice.assert_status(200);
        let token = alice.json::<Value>()["token"].as_str().unwrap().to_owned();
        let acme = invite::ROUTE.replace("{tenant}", "acme");
        let bob = json!({"username": "bob", "role": "member"});
        let manager = app.client().with_token(&token);
        manager.post_json(&acme, &bob).await.assert_status(204);

        let dave = app.post_json(login::ROUTE, &credentials("dave", PASSWORD)).await;
        dave.assert_status(200);
        let step: Value = dave.json();
        assert!(step.get("token").is_none(), "{step}");
        let challenge = step["two_factor"].as_str().unwrap().to_owned();
        let wrong = json!({"challenge": challenge, "code": "not-a-code"});
        app.post_json(login::TWO_FACTOR_ROUTE, &wrong)
            .await
            .assert_status(401)
            .assert_error_code("invalid_two_factor");
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap();
        let secret = TotpSecret::from_bytes(seed::DAVE_TOTP_SECRET).unwrap();
        let code = secret.code(now.as_secs() as i64 / TOTP_STEP_SECONDS);
        let right = json!({"challenge": challenge, "code": code});
        let verified = app.post_json(login::TWO_FACTOR_ROUTE, &right).await;
        verified.assert_status(200);
        assert!(verified.json::<Value>()["token"].is_string());
        app.shutdown().await.unwrap();
    });
}
