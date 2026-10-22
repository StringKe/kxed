//! `with_registration` 的自助注册页：开户后在轮换过的 session 上登录、不加入任何租户；用户名占用、密码太短与两次密码不一致留在表单上，
//! 注册与登录占同一份来源额度；不打开时没有这条路由，账户 service 不是 SeaORM 参考实现时预检与启动同样报错。

use super::seaorm::{database, plugin, PASSWORD, TOTP_KEY};
use super::service::Directory;
use super::support::{Browser, Reply};
use crate::{FlyAccountPlugin, FlyAccounts, FlyDatabaseAccountPlugin};
use axum::body::Body;
use axum::http::{header, Request, StatusCode};
use kxed_core::plugin::{Plugin, PluginId, ProcessLocalProbe};
use kxed_core::testing::{PluginHarness, RunningPluginHarness};
use kxed_core::ConfigLoader;
use kxed_livecell::Viewer;
use kxed_livecell_fly::account::NewAccount;
use kxed_livecell_fly::seaorm::account::MAX_SOURCE_FAILURES;
use kxed_plugin_seaorm::SeaOrmPlugin;
use std::sync::Arc;
use tower::ServiceExt;

async fn boot(plugin: FlyDatabaseAccountPlugin) -> RunningPluginHarness {
    database()
        .config_override("fly.accounts.totp_key", TOTP_KEY)
        .plugin(plugin)
        .boot_http(axum::Router::new(), None)
        .await
        .unwrap()
}

fn browser(running: &RunningPluginHarness) -> Browser {
    Browser {
        router: running.http().unwrap(),
        cookie: None,
    }
}

async fn submit(browser: &mut Browser, csrf: &str, username: &str, password: &str) -> Reply {
    let fields = [
        ("username", username),
        ("password", password),
        ("password_confirmation", password),
    ];
    browser.post("/account/register", csrf, &fields).await
}

#[tokio::test]
async fn register_signs_in_on_a_rotated_session_without_joining_a_tenant() {
    let mut running = boot(plugin().with_registration()).await;
    let accounts = running.require_state::<FlyAccounts>().unwrap();
    accounts
        .admin()
        .unwrap()
        .create_tenant("acme", "Acme")
        .await
        .unwrap();
    let mut erin = browser(&running);
    let login = erin.get("/account/login").await;
    assert!(
        login.html.contains("href=\"/account/register\""),
        "{}",
        login.html
    );
    let page = erin.get("/account/register").await;
    assert_eq!(page.status, StatusCode::OK, "{}", page.html);
    let anonymous = erin.cookie.clone();
    let created = submit(&mut erin, &page.csrf(), "erin", PASSWORD).await;
    assert_eq!(created.status, StatusCode::SEE_OTHER, "{}", created.html);
    assert_eq!(created.location.as_deref(), Some("/account/profile"));
    assert_ne!(erin.cookie, anonymous, "signing in rotates the session id");
    let profile = erin.get("/account/profile").await;
    assert_eq!(profile.status, StatusCode::OK, "{}", profile.html);
    assert!(profile.html.contains("value=\"erin\""), "{}", profile.html);
    let again = erin.get("/account/register").await;
    assert_eq!(again.location.as_deref(), Some("/account/profile"));

    let id = accounts
        .admin()
        .unwrap()
        .find_user_id("erin")
        .await
        .unwrap();
    let in_acme = Viewer::authenticated(id.expect("erin exists").to_string())
        .with_guard("user")
        .with_tenant("acme");
    assert_eq!(accounts.member_role_of(&in_acme).await.unwrap(), None);

    // 带 `return_to` 打开时随表单带回，注册后回到那里；不是成员的租户页照原地址打开。
    let mut frank = browser(&running);
    let page = frank.get("/account/register?return_to=/t/acme/admin").await;
    assert!(
        page.html.contains("value=\"/t/acme/admin\""),
        "{}",
        page.html
    );
    let fields = [
        ("username", "frank"),
        ("password", PASSWORD),
        ("password_confirmation", PASSWORD),
        ("return_to", "/t/acme/admin"),
    ];
    let created = frank.post("/account/register", &page.csrf(), &fields).await;
    assert_eq!(created.location.as_deref(), Some("/t/acme/admin"));
    running.shutdown().await.unwrap();
}

#[tokio::test]
async fn register_failures_keep_the_form_and_share_the_login_source_quota() {
    let mut running = boot(plugin().with_registration()).await;
    let mut first = browser(&running);
    let page = first.get("/account/register").await;
    let created = submit(&mut first, &page.csrf(), "erin", PASSWORD).await;
    assert_eq!(created.status, StatusCode::SEE_OTHER, "{}", created.html);

    let mut visitor = browser(&running);
    let csrf = visitor.get("/account/register").await.csrf();
    let taken = submit(&mut visitor, &csrf, "erin", PASSWORD).await;
    assert_eq!(taken.status, StatusCode::CONFLICT, "{}", taken.html);
    assert!(taken.html.contains("Username is already taken"));
    assert!(
        taken.html.contains("value=\"erin\""),
        "the username is kept"
    );
    let short = submit(&mut visitor, &csrf, "zoe", "short").await;
    assert_eq!(short.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(
        short.html.contains("at least 12 characters"),
        "{}",
        short.html
    );
    let fields = [
        ("username", "zoe"),
        ("password", PASSWORD),
        ("password_confirmation", "a different password"),
    ];
    let mismatch = visitor.post("/account/register", &csrf, &fields).await;
    assert_eq!(mismatch.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(mismatch.html.contains("The passwords do not match"));

    // 成功、占用与太短各占了一次来源额度，字段校验不占；不合规的用户名同样计数，占满后注册与登录同样 429。
    for _ in 3..MAX_SOURCE_FAILURES {
        let invalid = submit(&mut visitor, &csrf, "bell\u{7}", PASSWORD).await;
        assert_eq!(invalid.status, StatusCode::UNPROCESSABLE_ENTITY);
    }
    let limited = submit(&mut visitor, &csrf, "yara", PASSWORD).await;
    assert_eq!(limited.status, StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(limited.retry_after.as_deref(), Some("30"));
    let accounts = running.require_state::<FlyAccounts>().unwrap();
    let yara = accounts.admin().unwrap().find_user_id("yara").await;
    assert_eq!(
        yara.unwrap(),
        None,
        "a limited registration creates nothing"
    );
    let csrf = visitor.get("/account/login").await.csrf();
    let credentials = [("username", "erin"), ("password", PASSWORD)];
    let login = visitor.post("/account/login", &csrf, &credentials).await;
    assert_eq!(
        login.status,
        StatusCode::TOO_MANY_REQUESTS,
        "{}",
        login.html
    );
    running.shutdown().await.unwrap();
}

#[tokio::test]
async fn register_is_not_routed_unless_opened() {
    let mut running = boot(plugin()).await;
    let accounts = running.require_state::<FlyAccounts>().unwrap();
    let account = NewAccount {
        username: "frank",
        display_name: "Frank",
        password: PASSWORD,
    };
    accounts
        .admin()
        .unwrap()
        .create_user(account)
        .await
        .unwrap();
    let mut frank = browser(&running);
    let page = frank.get("/account/login").await;
    assert!(!page.html.contains("/account/register"), "{}", page.html);
    let credentials = [("username", "frank"), ("password", PASSWORD)];
    let signed_in = frank
        .post("/account/login", &page.csrf(), &credentials)
        .await;
    assert_eq!(signed_in.location.as_deref(), Some("/account/profile"));
    for method in ["GET", "POST"] {
        let request = Request::builder()
            .method(method)
            .uri("/account/register")
            .header(header::COOKIE, frank.cookie.as_deref().unwrap())
            .body(Body::empty())
            .unwrap();
        let response = frank.router.clone().oneshot(request).await.unwrap();
        assert_eq!(response.status(), StatusCode::NOT_FOUND, "{method}");
    }
    running.shutdown().await.unwrap();
}

/// 注册页只开户在 SeaORM 参考实现上：`database` 接别的 service 时 `config check` 与 start 给出同一条配置错误。
#[tokio::test]
async fn register_needs_the_seaorm_account_service_in_check_and_start() {
    let open = || {
        let accounts = FlyAccounts::new("/account", "/admin", Arc::new(Directory::default()));
        FlyAccountPlugin::database(Arc::new(accounts.unwrap())).with_registration()
    };
    let probe = ProcessLocalProbe::new(
        ConfigLoader::testing().load().unwrap(),
        vec![PluginId::of::<SeaOrmPlugin>()],
    );
    let checked = open().check_config(&probe).unwrap_err().to_string();
    let started = PluginHarness::new()
        .config_override("database.url", "sqlite::memory:")
        .plugin(SeaOrmPlugin::new())
        .plugin(open())
        .boot()
        .await
        .err()
        .expect("start refuses the registration page")
        .to_string();
    for message in [&checked, &started] {
        assert!(
            message.contains("with_registration needs SeaOrmAccountService"),
            "{message}"
        );
    }
}
