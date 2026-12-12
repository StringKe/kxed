//! `FlyAccountPlugin::with_panels_ctx` 与 `FlyDatabaseAccountPlugin::with_panels_ctx` 端到端测试：
//! 验证在 `Plugin::start()` 阶段直接拿到已就绪的 `AppCtx`（可直接 `ctx.db()?`、`ctx.state::<T>()`），
//! 无需 `Arc<OnceLock<AppState>>` 偷渡状态，且回调失败时 cleanly 回滚。

use super::service::Directory;
use crate::auth::{AuthPlugin, MemoryAuthStore};
use crate::livecell::{FlyAccountPlugin, FlyAccounts, LivecellPlugin};
use crate::session::SessionPlugin;
use axum::body::{to_bytes, Body};
use axum::http::{Request, StatusCode};
use axum::Router;
use kxed_core::plugin::{Plugin, PluginBuild, PluginResult};
use kxed_core::testing::PluginHarness;
use kxed_livecell::fly::Panel;
use kxed_livecell::{LiveComponent, RenderCtx, RenderSink};
use percent_encoding::{utf8_percent_encode, NON_ALPHANUMERIC};
use std::sync::Arc;
use tower::ServiceExt;

fn form_cookie(cookies: &[String]) -> String {
    cookies
        .iter()
        .rev()
        .find_map(|raw| raw.split(';').next().map(str::to_owned))
        .expect("session cookie")
}

async fn login_cookie(router: &Router, username: &str, password: &str) -> String {
    let (_, get_cookies, _, login_html) =
        super::sso::send(router, "GET", "/account/login", None, &[], String::new()).await;
    let init_cookie = form_cookie(&get_cookies);
    let raw_csrf = super::sso::csrf_of(&login_html);
    let csrf = utf8_percent_encode(&raw_csrf, NON_ALPHANUMERIC);
    let (status, post_cookies, _, _) = super::sso::send(
        router,
        "POST",
        "/account/login",
        Some(&init_cookie),
        &[],
        format!("csrf={csrf}&username={username}&password={password}"),
    )
    .await;
    assert_eq!(status, StatusCode::SEE_OTHER);
    form_cookie(&post_cookies)
}

#[derive(Clone, Debug)]
struct CustomBanner(String);

struct CustomStatePlugin(String);

impl Plugin for CustomStatePlugin {
    fn build(&mut self, ctx: &mut PluginBuild) -> PluginResult {
        ctx.provide(CustomBanner(self.0.clone()))?;
        Ok(())
    }
}

struct BannerPage(String);

impl LiveComponent for BannerPage {
    fn render(&self, _: RenderCtx<'_>, sink: &mut RenderSink<'_>) {
        sink.buf.push_escaped(&self.0);
    }
}

#[tokio::test]
async fn fly_account_plugin_with_panels_ctx_reads_app_state_without_oncelock() {
    let store = Arc::new(MemoryAuthStore::new(256).unwrap());
    let directory = Arc::new(Directory::default());
    let livecell = LivecellPlugin::new();
    let runtime = livecell.runtime();
    let accounts = Arc::new(FlyAccounts::new("/account", "/admin/home", directory).unwrap());

    let mut running = PluginHarness::new()
        .config_override("audit.actor_id_type", "varchar")
        .config_override("session.cookie.secure", false)
        .plugin(CustomStatePlugin("hello-from-app-ctx".to_owned()))
        .plugin(SessionPlugin::new())
        .plugin(
            AuthPlugin::new()
                .with_store(store, accounts.clone())
                .with_sessions(),
        )
        .plugin(
            FlyAccountPlugin::new(accounts).with_panels_ctx(move |accounts, ctx| {
                let banner = ctx
                    .state::<CustomBanner>()
                    .ok_or("CustomBanner missing from AppCtx")?;
                let text = banner.0.clone();
                Panel::new("admin", "/admin", accounts)
                    .page("home", "Home", move || BannerPage(text.clone()))
                    .register(&runtime)?;
                Ok(())
            }),
        )
        .plugin(livecell)
        .boot_http(Router::new(), None)
        .await
        .unwrap();
    let router = running.http().unwrap();

    // 登录并访问由 with_panels_ctx 注册的页面，验证状态已从 AppCtx 直接注入。
    let cookie = login_cookie(&router, "alice", "correct-password").await;

    let res = router
        .clone()
        .oneshot(
            Request::get("/admin/home")
                .header(axum::http::header::COOKIE, cookie)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let body = to_bytes(res.into_body(), 1024 * 1024).await.unwrap();
    assert!(
        String::from_utf8_lossy(&body).contains("hello-from-app-ctx"),
        "panel page should render state read from AppCtx"
    );
    running.shutdown().await.unwrap();
}

#[tokio::test]
async fn fly_account_plugin_with_panels_ctx_error_rolls_back_accounts() {
    let store = Arc::new(MemoryAuthStore::new(256).unwrap());
    let directory = Arc::new(Directory::default());
    let accounts = Arc::new(FlyAccounts::new("/account", "/admin/home", directory).unwrap());

    let err = PluginHarness::new()
        .config_override("audit.actor_id_type", "varchar")
        .config_override("session.cookie.secure", false)
        .plugin(SessionPlugin::new())
        .plugin(
            AuthPlugin::new()
                .with_store(store, accounts.clone())
                .with_sessions(),
        )
        .plugin(
            FlyAccountPlugin::new(accounts.clone())
                .with_panels_ctx(|_, _| Err("panel init failed".into())),
        )
        .boot()
        .await
        .err()
        .expect("boot must fail when with_panels_ctx returns Err")
        .to_string();
    assert!(err.contains("panel init failed"), "{err}");
    // 回滚后账户句柄应已卸载，不残留已安装态。
    assert!(accounts.uninstall().is_ok());
}

#[cfg(all(feature = "livecell-fly-seaorm", feature = "seaorm-sqlite"))]
#[tokio::test]
async fn fly_database_account_plugin_with_panels_ctx_supports_db_and_state() {
    use crate::seaorm::AppCtxDatabase;
    use kxed_livecell::fly::account::NewAccount;

    let livecell = LivecellPlugin::new();
    let runtime = livecell.runtime();
    let seen_db = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let seen_db_cb = seen_db.clone();
    let handed: Arc<std::sync::Mutex<Option<Arc<FlyAccounts>>>> = Arc::default();
    let slot = handed.clone();

    let mut running = super::seaorm::database()
        .config_override("fly.accounts.totp_key", super::seaorm::TOTP_KEY)
        .config_override("session.cookie.secure", false)
        .plugin(CustomStatePlugin("seaorm-ctx-banner".to_owned()))
        .plugin(
            FlyAccountPlugin::seaorm("/account", "/admin/home", super::seaorm::tables())
                .unwrap()
                .with_panels_ctx(move |panels, ctx| {
                    let db = ctx.db()?;
                    assert_eq!(
                        format!("{:?}", db.get_database_backend()),
                        format!("{:?}", panels.connection().get_database_backend())
                    );
                    let banner = ctx
                        .state::<CustomBanner>()
                        .ok_or("CustomBanner missing from AppCtx")?;
                    assert_eq!(
                        panels.ctx().state::<CustomBanner>().unwrap().0,
                        "seaorm-ctx-banner"
                    );
                    seen_db_cb.store(true, std::sync::atomic::Ordering::SeqCst);
                    *slot.lock().unwrap() = Some(panels.accounts());
                    let text = banner.0.clone();
                    Panel::new("admin", "/admin", panels.accounts())
                        .page("home", "Home", move || BannerPage(text.clone()))
                        .register(&runtime)?;
                    Ok(())
                }),
        )
        .plugin(livecell)
        .boot_http(Router::new(), None)
        .await
        .unwrap();

    assert!(seen_db.load(std::sync::atomic::Ordering::SeqCst));
    let accounts = handed.lock().unwrap().clone().expect("panels ran");
    let admin = accounts.admin().unwrap();
    admin.create_tenant("acme", "Acme").await.unwrap();
    let bob = admin
        .create_user(NewAccount {
            username: "bob",
            display_name: "Bob",
            password: super::seaorm::PASSWORD,
        })
        .await
        .unwrap();
    admin
        .add_member_in_tenant(bob, "acme", "admin")
        .await
        .unwrap();

    let router = running.http().unwrap();
    let cookie = login_cookie(&router, "bob", super::seaorm::PASSWORD).await;

    let res = router
        .clone()
        .oneshot(
            Request::get("/admin/home")
                .header(axum::http::header::COOKIE, cookie)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let body = to_bytes(res.into_body(), 1024 * 1024).await.unwrap();
    assert!(
        String::from_utf8_lossy(&body).contains("seaorm-ctx-banner"),
        "panel page should render state from FlyDatabaseAccountPlugin::with_panels_ctx"
    );
    running.shutdown().await.unwrap();
}
