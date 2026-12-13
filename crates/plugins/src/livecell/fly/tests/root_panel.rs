use super::service::Directory;
use super::support::Browser;
use crate::auth::{AuthPlugin, MemoryAuthStore};
use crate::livecell::{FlyAccountPlugin, FlyAccounts, LivecellPlugin};
use crate::session::SessionPlugin;
use axum::body::Body;
use axum::http::{header, Request, StatusCode};
use axum::routing::get;
use axum::Router;
use kxed_core::auth::{
    Authorizer, AuthzDecision, AuthzError, AuthzRequest, BoxFuture, FilterPlan, FilterRequest,
};
use kxed_core::testing::PluginHarness;
use kxed_livecell::fly::Panel;
use kxed_livecell::sdui::Brand;
use kxed_livecell::{LiveComponent, RenderCtx, RenderSink};
use serde_json::json;
use std::sync::Arc;
use tower::ServiceExt;

struct AllowAll;

impl Authorizer for AllowAll {
    fn inspect<'a>(
        &'a self,
        _request: &'a AuthzRequest,
    ) -> BoxFuture<'a, Result<AuthzDecision, AuthzError>> {
        Box::pin(async { Ok(AuthzDecision::allow(vec![], 0)) })
    }

    fn plan_filter<'a>(
        &'a self,
        _request: &'a FilterRequest,
    ) -> BoxFuture<'a, Result<FilterPlan, AuthzError>> {
        Box::pin(async { Ok(FilterPlan::AllowAll) })
    }
}

struct RootPage(&'static str);

impl LiveComponent for RootPage {
    fn title(&self) -> Option<String> {
        Some(self.0.to_owned())
    }

    fn render(&self, _ctx: RenderCtx<'_>, sink: &mut RenderSink<'_>) {
        sink.buf.push_raw("<section>");
        sink.buf.push_text(self.0);
        sink.buf.push_raw("</section>");
    }
}

/// 根路径 Panel 端到端回归：验证与 `/api/*`、`/account/*`、`/account/tokens` 零冲突，
/// 登录后回落 `/`、侧栏精确高亮，以及多 Panel 共存时按最长前缀解析宿主壳层。
#[tokio::test]
async fn root_mounted_panel_coexists_with_api_account_and_sub_panels() {
    let directory = Arc::new(Directory::default());
    let accounts = Arc::new(FlyAccounts::new("/account", "/", directory).expect("valid accounts"));
    let livecell = LivecellPlugin::new();
    let runtime = livecell.runtime();

    let extra_routes = Router::new().route("/api/ping", get(|| async { "pong" }));

    let mut running = PluginHarness::new()
        .config_override("audit.actor_id_type", "varchar")
        .config_override("auth.default_policy", "required")
        .config_override("auth.anonymous_paths", json!(["/api/ping"]))
        .config_override("auth.stateful.token_lifetime", "90d")
        .config_override("i18n.supported", json!(["en", "zh-CN"]))
        .plugin(SessionPlugin::new())
        .plugin(
            AuthPlugin::new()
                .with_store(MemoryAuthStore::new(64).unwrap(), accounts.clone())
                .with_authorizer(Arc::new(AllowAll))
                .with_sessions(),
        )
        .plugin(
            FlyAccountPlugin::new(accounts.clone())
                .with_api_tokens(Vec::new())
                .with_panels_ctx(move |accounts, _ctx| {
                    Panel::new("root", "/", accounts.clone())
                        .brand(Brand::make("Root Console").url("/"))
                        .page("", "Overview", || RootPage("root-overview"))
                        .page("users", "Users", || RootPage("root-users"))
                        .with_api_tokens(Vec::new())
                        .register(&runtime)?;
                    Panel::new("ops", "/ops", accounts)
                        .brand(Brand::make("Ops Console").url("/ops"))
                        .page("", "Ops Home", || RootPage("ops-home"))
                        .register(&runtime)?;
                    Ok(())
                }),
        )
        .plugin(livecell)
        .boot_http(extra_routes, None)
        .await
        .expect("boot root panel app without route collisions");

    let router = running.http().expect("http router");

    // 1) 同级 /api/ping 正常响应，不被根路径 Panel 吞掉
    let ping = router
        .clone()
        .oneshot(Request::get("/api/ping").body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(ping.status(), StatusCode::OK);

    // 2) 未登录 GET / 跳转到 /account/login?return_to=%2F
    let anon = router
        .clone()
        .oneshot(
            Request::get("/")
                .header(header::ACCEPT, "text/html")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(anon.status(), StatusCode::FOUND);
    assert_eq!(
        anon.headers()
            .get(header::LOCATION)
            .and_then(|v| v.to_str().ok()),
        Some("/account/login?return_to=%2F")
    );

    // 3) 登录后落地 `/`、访问 `/users`、`/tokens` 与 `/account/tokens` 互不冲突
    let mut browser = Browser {
        router: router.clone(),
        cookie: None,
    };
    browser.login().await;

    let home = browser.get("/").await;
    assert_eq!(home.status, StatusCode::OK, "{}", home.html);
    assert!(home.html.contains("root-overview"));
    assert!(home.html.contains("data-livecell-base=\"/\""));
    assert!(home.html.contains("href=\"/users\""));
    assert!(home.html.contains("href=\"/tokens\""));
    assert!(
        !home.html.contains("href=\"//"),
        "root panel must never emit double-slash links: {}",
        home.html
    );

    let users = browser.get("/users").await;
    assert_eq!(users.status, StatusCode::OK, "{}", users.html);
    assert!(users.html.contains("root-users"));
    assert!(
        !users.html.contains("aria-current=\"page\" href=\"/\""),
        "root overview nav must not stay active on /users"
    );

    let panel_tokens = browser.get("/tokens").await;
    assert_eq!(panel_tokens.status, StatusCode::OK, "{}", panel_tokens.html);
    let account_tokens = browser.get("/account/tokens").await;
    assert_eq!(
        account_tokens.status,
        StatusCode::OK,
        "{}",
        account_tokens.html
    );

    // 4) 多 Panel 共存：/account/profile?return_to=/ops 继承 Ops Console 而非 Root Console
    let ops_profile = browser.get("/account/profile?return_to=%2Fops").await;
    assert_eq!(ops_profile.status, StatusCode::OK, "{}", ops_profile.html);
    assert!(
        ops_profile.html.contains("Ops Console"),
        "most-specific /ops shell must win over /: {}",
        ops_profile.html
    );

    running.shutdown().await.expect("shutdown");
}
