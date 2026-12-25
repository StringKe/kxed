mod challenge;
mod service;

use super::support::Browser;
use crate::auth::{AppCtxAuth, AuthPlugin, MemoryAuthStore};
use crate::livecell::{AppCtxLivecell, FlyAccountPlugin, FlyAccounts, LivecellPlugin};
use crate::session::{Session, SessionPlugin};
use kxed_core::http::Router;
use kxed_core::http::StatusCode;
use kxed_core::http::extract::Extension;
use kxed_core::http::extract::Json;
use kxed_core::http::router::{get, post};
use kxed_core::testing::PluginHarness;
use kxed_core::{AppCtx, AppErr, RequestContext};
use kxed_livecell::Viewer;
use kxed_livecell::fly::Panel;
use kxed_livecell::fly::account::{AccountLogin, AccountPrincipal, AccountService};
use serde_json::json;
use service::{SsoAccountService, WorkPage};
use std::sync::Arc;

fn sso_principal() -> AccountPrincipal {
    AccountPrincipal {
        subject: "alice-sso".to_owned(),
        security_stamp: "stamp-1".to_owned(),
    }
}

async fn sso_login() -> &'static str {
    "SSO login page"
}

async fn sso_callback(ctx: AppCtx, session: Session) -> Result<Json<serde_json::Value>, AppErr> {
    let accounts = ctx.fly_accounts()?;
    accounts
        .login_principal(&session, sso_principal(), false)
        .await?;
    let leftover = ctx
        .auth_sessions()?
        .take_intended(&session)
        .await
        .map_err(|_| AppErr::internal("session read failed"))?;
    Ok(Json(json!({ "leftover_intended": leftover })))
}

async fn sso_begin_direct(
    ctx: AppCtx,
    session: Session,
) -> Result<Json<serde_json::Value>, AppErr> {
    let accounts = ctx.fly_accounts()?;
    let done = accounts
        .begin_principal_login(&session, AccountLogin::Authenticated(sso_principal()), true)
        .await?;
    Ok(Json(json!({ "authenticated": done })))
}

async fn sso_begin_challenge(
    ctx: AppCtx,
    session: Session,
) -> Result<Json<serde_json::Value>, AppErr> {
    let accounts = ctx.fly_accounts()?;
    let done = accounts
        .begin_principal_login(&session, AccountLogin::Challenge(sso_principal()), false)
        .await?;
    Ok(Json(json!({ "authenticated": done })))
}

async fn who(Extension(ctx): Extension<RequestContext>) -> Json<serde_json::Value> {
    Json(match ctx.identity() {
        Some(identity) => json!({
            "guard": identity.guard().as_str(),
            "subject": identity.subject(),
            "tenant": identity.tenant(),
            "session": identity.auth_session(),
        }),
        None => json!({ "subject": null }),
    })
}

async fn current_viewer(browser: &mut Browser) -> Viewer {
    let reply = browser.get("/who").await;
    let value: serde_json::Value = serde_json::from_str(&reply.html).unwrap();
    let mut viewer = Viewer::authenticated(value["subject"].as_str().unwrap())
        .with_guard(value["guard"].as_str().unwrap())
        .with_auth_session(value["session"].as_str().unwrap());
    if let Some(tenant) = value["tenant"].as_str() {
        viewer = viewer.with_tenant(tenant);
    }
    viewer
}

#[tokio::test]
async fn external_login_passwordless_service_end_to_end_flow() {
    let service = Arc::new(SsoAccountService::new());
    let accounts =
        Arc::new(FlyAccounts::new("/admin", "/t/{tenant}/work", service.clone()).unwrap());
    let livecell = LivecellPlugin::new();
    Panel::new("ops", "/t/{tenant}", accounts.clone())
        .tenant_parameter("tenant")
        .page("work", "Workbench", || WorkPage)
        .register(&livecell.runtime())
        .unwrap();

    let plugin = FlyAccountPlugin::new(accounts.clone())
        .with_registration()
        .with_external_login("/sso/login");
    let listed: Vec<String> = plugin
        .route_table()
        .into_iter()
        .map(|route| route.path)
        .collect();
    assert!(
        !listed.iter().any(|path| path == "/admin/login"),
        "{listed:?}"
    );
    assert!(
        !listed.iter().any(|path| path == "/admin/register"),
        "{listed:?}"
    );
    assert!(
        !listed.iter().any(|path| path == "/admin/password"),
        "{listed:?}"
    );
    assert!(
        listed.iter().any(|path| path == "/admin/profile"),
        "{listed:?}"
    );

    let mut running = PluginHarness::new()
        .config_override("audit.actor_id_type", "varchar")
        .config_override("auth.default_policy", "required")
        .config_override("auth.anonymous_paths", json!(["/sso/callback", "/who"]))
        .plugin(SessionPlugin::new())
        .plugin(
            AuthPlugin::new()
                .with_store(MemoryAuthStore::new(128).unwrap(), accounts.clone())
                .with_sessions(),
        )
        .plugin(plugin.with_tenancy(crate::livecell::Tenancy::Multi))
        .plugin(livecell)
        .boot_http(
            Router::new()
                .route("/sso/login", get(sso_login))
                .route("/sso/callback", post(sso_callback))
                .route("/who", get(who)),
            None,
        )
        .await
        .unwrap();

    let mut browser = Browser {
        router: running.http().unwrap(),
        cookie: None,
    };

    // 未登录访问后台被重定向至 /sso/login（含 return_to）；直接打开 /admin/profile 也跳转至 /sso/login。
    let guest_panel = browser.open("/t/alpha/work").await;
    assert_eq!(guest_panel.status, StatusCode::FOUND);
    assert_eq!(
        guest_panel.location.as_deref(),
        Some("/sso/login?return_to=%2Ft%2Falpha%2Fwork")
    );
    let sso_page = browser
        .get("/sso/login?return_to=%2Ft%2Falpha%2Fwork")
        .await;
    assert_eq!(sso_page.status, StatusCode::OK);
    let original_cookie = browser.cookie.clone();

    let guest_profile = browser.get("/admin/profile").await;
    assert_eq!(guest_profile.status, StatusCode::SEE_OTHER);
    assert_eq!(guest_profile.location.as_deref(), Some("/sso/login"));

    // 应用自定义回调通过 login_principal 签入会话，轮换 cookie 并清理 intended。
    let signed_in = browser.post("/sso/callback", "", &[]).await;
    assert_eq!(signed_in.status, StatusCode::OK, "{}", signed_in.html);
    assert!(
        signed_in.html.contains("\"leftover_intended\":null"),
        "{}",
        signed_in.html
    );
    assert_ne!(browser.cookie, original_cookie);

    // 内置密码专属路由未挂载，均返回 404。
    assert_eq!(
        browser.get("/admin/login").await.status,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        browser.get("/admin/register").await.status,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        browser.post("/admin/password", "", &[]).await.status,
        StatusCode::NOT_FOUND
    );

    // 账户页隐藏改密与密码 TOTP 表单，资料修改、租户切换与二次确认正常运行。
    let profile = browser.get("/admin/profile").await;
    assert_eq!(profile.status, StatusCode::OK, "{}", profile.html);
    assert!(
        profile.html.contains("Alice") && profile.html.contains("action=\"/admin/profile\""),
        "{}",
        profile.html
    );
    assert!(
        !profile.html.contains("action=\"/admin/password\""),
        "{}",
        profile.html
    );
    assert!(
        !profile.html.contains("name=\"current_password\""),
        "{}",
        profile.html
    );
    assert!(
        !profile.html.contains("Change password"),
        "{}",
        profile.html
    );

    let updated = browser
        .post(
            "/admin/profile",
            &profile.csrf(),
            &[("display_name", "Alice Renamed")],
        )
        .await;
    assert_eq!(updated.status, StatusCode::SEE_OTHER);
    let refreshed = browser.get("/admin/profile").await;
    assert!(
        refreshed.html.contains("Alice Renamed"),
        "{}",
        refreshed.html
    );

    let switched = browser
        .post("/admin/tenant", &refreshed.csrf(), &[("tenant", "alpha")])
        .await;
    assert_eq!(switched.status, StatusCode::SEE_OTHER);
    assert_eq!(switched.location.as_deref(), Some("/t/alpha/work"));
    let work = browser.get("/t/alpha/work").await;
    assert_eq!(work.status, StatusCode::OK, "{}", work.html);
    assert!(
        work.html.contains("External-auth workbench"),
        "{}",
        work.html
    );

    let viewer = current_viewer(&mut browser).await;
    assert_eq!(viewer.tenant(), Some("alpha"));
    assert_eq!(
        service.confirm_reauth(&viewer, "otp", "123456").await,
        Ok(())
    );
    assert!(
        accounts
            .confirm_reauth(&viewer, "otp", "123456")
            .await
            .is_ok()
    );
    assert!(
        accounts
            .confirm_reauth(&viewer, "otp", "000000")
            .await
            .is_err()
    );
    assert!(
        accounts
            .confirm_reauth(&viewer, "password", "123456")
            .await
            .is_err()
    );

    // 登出重定向至外部 /sso/login 且会话立即失效。
    let profile = browser.get("/admin/profile").await;
    let logout = browser.post("/admin/logout", &profile.csrf(), &[]).await;
    assert_eq!(logout.status, StatusCode::SEE_OTHER);
    assert_eq!(logout.location.as_deref(), Some("/sso/login"));
    assert!(!accounts.is_session_valid(&viewer).await.unwrap());
    let after_logout = browser.get("/admin/profile").await;
    assert_eq!(after_logout.status, StatusCode::SEE_OTHER);
    assert_eq!(after_logout.location.as_deref(), Some("/sso/login"));

    running.shutdown().await.unwrap();
}
