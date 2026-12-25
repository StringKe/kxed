//! `with_registration` 的自助注册页：开户后在轮换过的 session 上登录、不加入任何租户；用户名占用、密码太短与两次密码不一致留在表单上，注册与登录占同一份来源额度；不打开时没有这条路由，开户经 `AccountService::register`，应用自己的 service 同样可用。

use super::roster::Roster;
use super::seaorm::{PASSWORD, TOTP_KEY, database, plugin};
use super::service::Directory;
use super::support::{Browser, Reply};
use crate::livecell::{FlyAccountPlugin, FlyAccounts, FlyDatabaseAccountPlugin};
use crate::seaorm::SeaOrmPlugin;
use kxed_core::http::body::Body;
use kxed_core::http::{Request, StatusCode, header};
use kxed_core::testing::{PluginHarness, RunningPluginHarness};
use kxed_livecell::Viewer;
use kxed_livecell::fly::account::{AccountService, NewAccount};

/// 与统一身份限流器（`IdentityRateLimiter`）单 IP 滑动窗口上限一致。
const MAX_SOURCE_FAILURES: usize = 60;
use std::sync::Arc;

async fn boot(plugin: FlyDatabaseAccountPlugin) -> RunningPluginHarness {
    database()
        .config_override("fly.accounts.totp_key", TOTP_KEY)
        .bundle(plugin)
        .boot_http(kxed_core::http::Router::new(), None)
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
    for i in 3..MAX_SOURCE_FAILURES {
        let name = format!("bell{i}\u{7}");
        let invalid = submit(&mut visitor, &csrf, &name, PASSWORD).await;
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

/// 注册页说「密码」，账户页改密仍说「新密码」：同一个 `PasswordRejected` 两处文案不同，两种语言都如此。
#[tokio::test]
async fn register_names_the_password_where_the_account_page_names_the_new_one() {
    let mut running = database()
        .config_override("fly.accounts.totp_key", TOTP_KEY)
        .config_override("i18n.supported", serde_json::json!(["en", "zh-CN"]))
        .bundle(plugin().with_registration())
        .plugin(crate::livecell::LivecellPlugin::new())
        .boot_http(kxed_core::http::Router::new(), None)
        .await
        .unwrap();
    let mut visitor = browser(&running);
    let csrf = visitor.get("/account/register").await.csrf();
    let short = [
        ("username", "zoe"),
        ("password", "short"),
        ("password_confirmation", "short"),
    ];
    let english = visitor.post("/account/register", &csrf, &short).await;
    assert_eq!(english.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(
        english
            .html
            .contains("The password must have at least 12 characters"),
        "{}",
        english.html
    );
    assert!(
        !english.html.contains("The new password"),
        "{}",
        english.html
    );
    let chinese = visitor
        .post_in("/account/register", &csrf, &short, "zh-CN")
        .await;
    assert!(
        chinese.html.contains("密码至少需要 12 个字符"),
        "{}",
        chinese.html
    );
    assert!(!chinese.html.contains("新密码"), "{}", chinese.html);
    let mismatch = [
        ("username", "zoe"),
        ("password", PASSWORD),
        ("password_confirmation", "a different password"),
    ];
    let chinese = visitor
        .post_in("/account/register", &csrf, &mismatch, "zh-CN")
        .await;
    assert!(
        chinese.html.contains("两次输入的密码不一致"),
        "{}",
        chinese.html
    );

    let created = submit(&mut visitor, &csrf, "erin", PASSWORD).await;
    assert_eq!(created.status, StatusCode::SEE_OTHER, "{}", created.html);
    let profile = visitor.get("/account/profile").await;
    let fields = [
        ("current_password", PASSWORD),
        ("password", "short"),
        ("password_confirmation", "short"),
    ];
    let changed = visitor
        .post_in("/account/password", &profile.csrf(), &fields, "zh-CN")
        .await;
    assert!(
        changed.html.contains("新密码至少需要 12 个字符"),
        "{}",
        changed.html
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
        let response = frank.router.clone().call_oneshot(request).await;
        assert_eq!(response.status(), StatusCode::NOT_FOUND, "{method}");
    }
    running.shutdown().await.unwrap();
}

async fn boot_service(service: impl AccountService) -> RunningPluginHarness {
    let accounts = FlyAccounts::new("/account", "/admin", service).unwrap();
    let plugin = FlyAccountPlugin::database(Arc::new(accounts)).with_registration();
    PluginHarness::new()
        .config_override("database.url", "sqlite::memory:")
        .plugin(SeaOrmPlugin::new())
        .bundle(plugin)
        .boot_http(kxed_core::http::Router::new(), None)
        .await
        .unwrap()
}

/// 注册经 `AccountService::register`：应用自己的 service 实现它就能注册并登录，没有实现的保持缺省 `Denied`，注册页 403 且不登录。
#[tokio::test]
async fn register_runs_on_any_account_service_that_implements_it() {
    let mut running = boot_service(Roster::default()).await;
    let mut erin = browser(&running);
    let page = erin.get("/account/register").await;
    assert_eq!(page.status, StatusCode::OK, "{}", page.html);
    let created = submit(&mut erin, &page.csrf(), "erin", PASSWORD).await;
    assert_eq!(created.status, StatusCode::SEE_OTHER, "{}", created.html);
    let profile = erin.get("/account/profile").await;
    assert_eq!(profile.status, StatusCode::OK, "{}", profile.html);
    assert!(profile.html.contains("value=\"erin\""), "{}", profile.html);
    let mut zoe = browser(&running);
    let csrf = zoe.get("/account/register").await.csrf();
    let short = submit(&mut zoe, &csrf, "zoe", "short").await;
    assert_eq!(short.status, StatusCode::UNPROCESSABLE_ENTITY);
    running.shutdown().await.unwrap();

    let mut running = boot_service(Directory::default()).await;
    let mut visitor = browser(&running);
    let page = visitor.get("/account/register").await;
    let refused = submit(&mut visitor, &page.csrf(), "erin", PASSWORD).await;
    assert_eq!(refused.status, StatusCode::FORBIDDEN, "{}", refused.html);
    let profile = visitor.get("/account/profile").await;
    assert_ne!(profile.status, StatusCode::OK, "{}", profile.html);
    running.shutdown().await.unwrap();
}
