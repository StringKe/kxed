use super::service::Directory;
use super::support::Browser;
use crate::auth::{
    AuthError, AuthGuard, AuthGuards, AuthPlugin, AuthPrincipal, AuthSessionValidator,
    LoginOptions, MemoryAuthStore, StoredAuthSession,
};
use crate::livecell::{FlyAccountPlugin, FlyAccounts};
use crate::session::{Session, SessionPlugin};
use kxed_core::ConfigLoader;
use kxed_core::RequestContext;
use kxed_core::http::Router;
use kxed_core::http::StatusCode;
use kxed_core::http::extract::Extension;
use kxed_core::http::extract::Json;
use kxed_core::http::router::get;
use kxed_core::plugin::{Plugin, PluginRegistry, ProcessLocalProbe};
use kxed_core::testing::{PluginHarness, PluginHarnessError, RunningPluginHarness};
use kxed_livecell::Viewer;
use serde_json::{Value, json};
use std::sync::Arc;

/// `user` guard 不是被测对象，它的账户总是有效。
struct Anyone;

impl AuthSessionValidator for Anyone {
    async fn is_valid(&self, _: &StoredAuthSession) -> Result<bool, AuthError> {
        Ok(true)
    }
}

fn user_guard() -> AuthPlugin {
    AuthPlugin::new()
        .with_store(store(), Arc::new(Anyone))
        .with_sessions()
}

fn admin_accounts(directory: Arc<Directory>) -> Arc<FlyAccounts> {
    Arc::new(
        FlyAccounts::new("/account", "/t/{tenant}/work", directory)
            .unwrap()
            .with_tenancy(crate::livecell::Tenancy::Multi)
            .with_guard("admin")
            .unwrap(),
    )
}

fn store() -> Arc<MemoryAuthStore> {
    Arc::new(MemoryAuthStore::new(16).unwrap())
}

async fn boot(
    accounts: Arc<FlyAccounts>,
    admin: AuthGuard,
    user: AuthPlugin,
) -> Result<RunningPluginHarness, PluginHarnessError> {
    PluginHarness::new()
        .config_override("audit.actor_id_type", "varchar")
        .config_override("auth.default_policy", "anonymous")
        .plugin(SessionPlugin::new())
        .plugin(user.guard(admin))
        .plugin(FlyAccountPlugin::new(accounts))
        .boot_http(
            Router::new()
                .route("/who", get(who))
                .route("/login-user", get(login_user)),
            None,
        )
        .await
}

async fn who(Extension(context): Extension<RequestContext>) -> Json<Value> {
    let identities = context.identities().map_or_else(Vec::new, |set| {
        set.iter()
            .map(|identity| json!({"guard": identity.guard().as_str(), "subject": identity.subject(), "session": identity.auth_session()}))
            .collect()
    });
    Json(Value::Array(identities))
}

async fn login_user(context: RequestContext, session: Session) -> &'static str {
    let sessions = context
        .state::<AuthGuards>()
        .unwrap()
        .get("user")
        .unwrap()
        .clone();
    sessions
        .login(&session, AuthPrincipal::new("bob"), LoginOptions::default())
        .await
        .unwrap();
    "ok"
}

async fn signed_in(browser: &mut Browser) -> Vec<(String, String)> {
    let identities: Vec<Value> = serde_json::from_str(&browser.get("/who").await.html).unwrap();
    identities
        .iter()
        .map(|identity| {
            (
                identity["guard"].as_str().unwrap().to_string(),
                identity["subject"].as_str().unwrap().to_string(),
            )
        })
        .collect()
}

#[tokio::test]
async fn accounts_on_a_named_guard_pass_a_challenge_without_signing_out_other_guards() {
    let directory = Arc::new(Directory::default());
    directory.require_totp();
    let accounts = admin_accounts(directory);
    let admin = AuthGuard::new("admin")
        .unwrap()
        .with_store(store(), accounts.clone())
        .with_sessions();
    let mut running = boot(accounts.clone(), admin, user_guard()).await.unwrap();
    let mut browser = Browser {
        router: running.http().unwrap(),
        cookie: None,
    };
    browser.get("/login-user").await;
    let bob = ("user".to_string(), "bob".to_string());
    // 进入挑战前轮换 cookie ID，另一个 guard 的登录必须随新 ID 迁移。
    assert_eq!(
        browser.login().await.location.as_deref(),
        Some("/account/challenge")
    );
    assert_eq!(signed_in(&mut browser).await, std::slice::from_ref(&bob));
    let page = browser.get("/account/challenge").await;
    let verified = browser
        .post(
            "/account/challenge",
            &page.csrf(),
            &[("code", "recovery-code")],
        )
        .await;
    assert_eq!(verified.status, StatusCode::SEE_OTHER);
    let mut identities = signed_in(&mut browser).await;
    identities.sort();
    assert_eq!(
        identities,
        [("admin".to_string(), "alice".to_string()), bob]
    );

    let who: Vec<Value> = serde_json::from_str(&browser.get("/who").await.html).unwrap();
    let alice = who
        .iter()
        .find(|identity| identity["guard"] == "admin")
        .unwrap();
    let viewer = Viewer::authenticated("alice")
        .with_guard("admin")
        .with_auth_session(alice["session"].as_str().unwrap());
    assert!(accounts.is_session_valid(&viewer).await.unwrap());
    assert!(
        !accounts
            .is_session_valid(&viewer.clone().with_guard("user"))
            .await
            .unwrap()
    );
    running.shutdown().await.unwrap();
}

/// 其他 guard 让 cookie session 存活时，已完成的挑战也不能在登出后被再次提交。
#[tokio::test]
async fn a_completed_challenge_does_not_survive_logout_while_another_guard_keeps_the_session() {
    let directory = Arc::new(Directory::default());
    directory.require_totp();
    let accounts = admin_accounts(directory);
    let admin = AuthGuard::new("admin")
        .unwrap()
        .with_store(store(), accounts.clone())
        .with_sessions();
    let mut running = boot(accounts, admin, user_guard()).await.unwrap();
    let mut browser = Browser {
        router: running.http().unwrap(),
        cookie: None,
    };
    browser.get("/login-user").await;
    browser.login().await;
    let page = browser.get("/account/challenge").await;
    let verified = browser
        .post(
            "/account/challenge",
            &page.csrf(),
            &[("code", "recovery-code")],
        )
        .await;
    assert_eq!(verified.status, StatusCode::SEE_OTHER);
    let profile = browser.get("/account/profile").await;
    let signed_out = browser.post("/account/logout", &profile.csrf(), &[]).await;
    assert_eq!(signed_out.location.as_deref(), Some("/account/login"));
    let bob = ("user".to_string(), "bob".to_string());
    assert_eq!(signed_in(&mut browser).await, [bob]);
    assert_eq!(
        browser.get("/account/challenge").await.status,
        StatusCode::UNAUTHORIZED
    );
    running.shutdown().await.unwrap();
}

#[tokio::test]
async fn a_stale_challenge_is_dropped_without_signing_out_other_guards() {
    let directory = Arc::new(Directory::default());
    directory.require_totp();
    let accounts = admin_accounts(directory.clone());
    let admin = AuthGuard::new("admin")
        .unwrap()
        .with_store(store(), accounts.clone())
        .with_sessions();
    let mut running = boot(accounts, admin, user_guard()).await.unwrap();
    let mut browser = Browser {
        router: running.http().unwrap(),
        cookie: None,
    };
    browser.get("/login-user").await;
    assert_eq!(
        browser.login().await.location.as_deref(),
        Some("/account/challenge")
    );
    directory.revoke();
    assert_eq!(
        browser.get("/account/challenge").await.status,
        StatusCode::UNAUTHORIZED
    );
    let bob = ("user".to_string(), "bob".to_string());
    assert_eq!(signed_in(&mut browser).await, [bob]);
    running.shutdown().await.unwrap();
}

/// 登录页只属于账户所在的 `admin` guard：`user` guard 的页面导航仍是 401，已登录后台的管理员打开它时不会被送到 Fly 登录页、再被登录页按已登录送回原地址，形成重定向循环。
#[tokio::test]
async fn the_login_page_belongs_to_the_account_guard_and_other_guard_pages_never_loop() {
    let accounts = admin_accounts(Arc::new(Directory::default()));
    let admin = AuthGuard::new("admin")
        .unwrap()
        .with_store(store(), accounts.clone())
        .with_sessions();
    let routes = Router::new()
        .route("/shop/orders", get(|| async { "shop" }))
        .route("/t/acme/work", get(|| async { "work" }));
    let mut running = PluginHarness::new()
        .config_override("audit.actor_id_type", "varchar")
        .config_override("auth.default_policy", "required")
        .config_override(
            "auth.guard_paths",
            json!([{"prefix": "/t", "guard": "admin"}]),
        )
        .plugin(SessionPlugin::new())
        .plugin(user_guard().guard(admin))
        .plugin(FlyAccountPlugin::new(accounts))
        .boot_http(routes, None)
        .await
        .unwrap();
    let mut browser = Browser {
        router: running.http().unwrap(),
        cookie: None,
    };
    let panel = browser.open("/t/acme/work").await;
    assert_eq!(panel.status, StatusCode::FOUND);
    assert_eq!(
        panel.location.as_deref(),
        Some("/account/login?return_to=%2Ft%2Facme%2Fwork")
    );
    let shop = browser.open("/shop/orders").await;
    assert_eq!(
        (shop.status, shop.location),
        (StatusCode::UNAUTHORIZED, None)
    );
    browser.login().await;
    let shop = browser.open("/shop/orders").await;
    assert_eq!(
        (shop.status, shop.location),
        (StatusCode::UNAUTHORIZED, None),
        "a signed-in admin is not sent to the Fly login page"
    );
    assert_eq!(browser.open("/t/acme/work").await.status, StatusCode::OK);
    running.shutdown().await.unwrap();
}

#[tokio::test]
async fn accounts_fail_to_start_when_their_guard_has_no_cookie_login() {
    let directory = Arc::new(Directory::default());
    let accounts = admin_accounts(directory);
    let admin = AuthGuard::new("admin")
        .unwrap()
        .with_store(store(), accounts.clone());
    let user = AuthPlugin::new()
        .with_store(store(), accounts.clone())
        .with_sessions();
    let error = match boot(accounts, admin, user).await {
        Ok(mut running) => {
            running.shutdown().await.unwrap();
            panic!("accounts must not fall back to the default guard");
        }
        Err(error) => error.to_string(),
    };
    assert!(error.contains("guard `admin`"), "{error}");
}

/// `FlyAccounts::with_guard` 写了 AuthPlugin 没有声明的 guard：Fly 在 `declare` 里发布登录页，AuthPlugin 读到后在 `config check` 的预检与启动里报同一条配置错误。
#[tokio::test]
async fn accounts_on_an_undeclared_guard_fail_the_config_check_and_the_boot() {
    let accounts = admin_accounts(Arc::new(Directory::default()));
    let mut registry = PluginRegistry::new();
    registry
        .register(user_guard())
        .register(FlyAccountPlugin::new(accounts.clone()));
    let config = ConfigLoader::testing()
        .with_override("audit.actor_id_type", "varchar")
        .unwrap();
    let probe = ProcessLocalProbe::new(config.load().unwrap(), Vec::new())
        .with_published(registry.published());
    let checked = user_guard()
        .check_config(&probe)
        .expect_err("the config check sees the undeclared guard")
        .to_string();
    assert!(
        checked.contains("authentication guard admin, which is not declared"),
        "{checked}"
    );
    let error = PluginHarness::new()
        .config_override("audit.actor_id_type", "varchar")
        .plugin(SessionPlugin::new())
        .plugin(user_guard())
        .plugin(FlyAccountPlugin::new(accounts))
        .boot()
        .await
        .err()
        .expect("an undeclared account guard must fail");
    assert!(error.is_configuration(), "{error}");
    assert!(error.to_string().contains(&checked), "{error}");
}
