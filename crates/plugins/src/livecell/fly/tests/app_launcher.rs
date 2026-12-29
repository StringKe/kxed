use crate::auth::{AuthPlugin, MemoryAuthStore};
use crate::livecell::LivecellPlugin;
use crate::livecell::fly::tests::service::Directory;
use crate::livecell::fly::tests::support::Browser;
use crate::livecell::fly::{
    AppLauncherCard, AppLauncherConfig, FlyAccountPlugin, FlyAccounts, app_launcher_router,
    render_app_launcher_html,
};
use crate::session::SessionPlugin;
use kxed_core::auth::{
    Authorizer, AuthzDecision, AuthzError, AuthzRequest, DenyReason, FilterPlan, FilterRequest,
};
use kxed_core::http::body::{Body, to_bytes};
use kxed_core::http::{Request, StatusCode, header};
use kxed_core::testing::PluginHarness;
use kxed_livecell::fly::AppLink;
use kxed_livecell::{Language, Locale, Viewer};
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

struct AllowOnlySlugAuthorizer {
    allowed_slug: &'static str,
}

impl Authorizer for AllowOnlySlugAuthorizer {
    fn inspect<'a>(
        &'a self,
        request: &'a AuthzRequest,
    ) -> Pin<Box<dyn Future<Output = Result<AuthzDecision, AuthzError>> + Send + 'a>> {
        let allowed = request
            .resource
            .as_ref()
            .is_some_and(|r| r.id.as_ref() == format!("app:{}", self.allowed_slug));
        Box::pin(async move {
            Ok(if allowed {
                AuthzDecision::allow(vec![], 0)
            } else {
                AuthzDecision::deny(vec![], DenyReason::NoMatchingPermit, 0)
            })
        })
    }

    fn plan_filter<'a>(
        &'a self,
        _request: &'a FilterRequest,
    ) -> Pin<Box<dyn Future<Output = Result<FilterPlan, AuthzError>> + Send + 'a>> {
        Box::pin(async { Ok(FilterPlan::DenyAll) })
    }
}

#[tokio::test]
async fn app_launcher_router_enforces_auth_cedar_acl_no_store_and_trilingual_html() {
    let authorizer: Arc<dyn Authorizer> = Arc::new(AllowOnlySlugAuthorizer {
        allowed_slug: "alpha",
    });
    let accounts = Arc::new(
        FlyAccounts::new(
            "/account",
            "/t/{tenant}/work",
            Arc::new(Directory::default()),
        )
        .unwrap()
        .with_accessible_apps([
            AppLink::new("Alpha Console", "https://alpha.example.com/admin")
                .slug("alpha")
                .description("Allowed app"),
            AppLink::new("Secret Beta", "https://beta.example.com/admin")
                .slug("beta")
                .description("Denied app"),
        ]),
    );
    let launcher_cfg = AppLauncherConfig::new()
        .with_path("/")
        .with_brand("Growth Portal")
        .with_console_url("https://hub.example.com/admin")
        .with_strict_production_urls(true);
    let launcher_route = app_launcher_router((*accounts).clone(), launcher_cfg);

    let mut running = PluginHarness::new()
        .config_override("audit.actor_id_type", "varchar")
        .config_override("auth.default_policy", "anonymous")
        .plugin(SessionPlugin::new())
        .plugin(
            AuthPlugin::new()
                .with_authorizer(authorizer)
                .with_store(
                    Arc::new(MemoryAuthStore::new(64).unwrap()),
                    accounts.clone(),
                )
                .with_sessions(),
        )
        .plugin(LivecellPlugin::new())
        .plugin(FlyAccountPlugin::new(accounts.clone()))
        .boot_http(launcher_route, None)
        .await
        .unwrap();

    let router = running.http().unwrap();

    // 未登录访问 / -> 303 重定向至登录页、带 Cache-Control: no-store 且不泄露卡片
    let anon_resp = router
        .clone()
        .call_oneshot(Request::builder().uri("/").body(Body::empty()).unwrap())
        .await;
    assert_eq!(anon_resp.status(), StatusCode::SEE_OTHER);
    assert_eq!(
        anon_resp
            .headers()
            .get(header::CACHE_CONTROL)
            .and_then(|v| v.to_str().ok()),
        Some("no-store")
    );
    assert!(
        anon_resp
            .headers()
            .get(header::LOCATION)
            .and_then(|v| v.to_str().ok())
            .is_some_and(|loc| loc.starts_with("/account/login")),
        "unauthenticated request must redirect to login"
    );
    let anon_body = String::from_utf8(
        to_bytes(anon_resp.into_body(), 64 * 1024)
            .await
            .unwrap()
            .to_vec(),
    )
    .unwrap();
    assert!(!anon_body.contains("Alpha Console"));
    assert!(!anon_body.contains("Secret Beta"));

    // 登录后访问 / -> 仅渲染 Cedar 放行的 alpha，隐藏 beta，且带 Cache-Control: no-store
    let mut browser = Browser {
        router: router.clone(),
        cookie: None,
    };
    let login = browser.get("/account/login").await;
    let _ = browser
        .post(
            "/account/login",
            &login.csrf(),
            &[("username", "alice"), ("password", "correct-password")],
        )
        .await;
    let cookie = browser.cookie.clone().expect("logged-in cookie");
    let authed_resp = router
        .call_oneshot(
            Request::builder()
                .uri("/")
                .header(header::COOKIE, cookie)
                .body(Body::empty())
                .unwrap(),
        )
        .await;
    assert_eq!(authed_resp.status(), StatusCode::OK);
    assert_eq!(
        authed_resp
            .headers()
            .get(header::CACHE_CONTROL)
            .and_then(|v| v.to_str().ok()),
        Some("no-store")
    );
    let authed_body = String::from_utf8(
        to_bytes(authed_resp.into_body(), 256 * 1024)
            .await
            .unwrap()
            .to_vec(),
    )
    .unwrap();
    assert!(authed_body.contains("Alpha Console"));
    assert!(authed_body.contains("https://alpha.example.com/admin"));
    assert!(!authed_body.contains("Secret Beta"));

    running.shutdown().await.unwrap();

    // 严格生产 URL 降级（不安全 URL 不渲染 <a href>）、空态与中/英/印三语文案校验
    let viewer = Viewer::authenticated("alice");
    let cards = vec![
        AppLauncherCard::new("ok", "Good App", "https://good.example.com/admin").with_badge("Prod"),
        AppLauncherCard::new("bad", "Loopback App", "http://127.0.0.1:9000/admin"),
    ];
    let strict_cfg = AppLauncherConfig::new()
        .with_console_url("javascript:alert(1)")
        .with_strict_production_urls(true);

    let html_en = render_app_launcher_html(
        &Language::default(),
        &viewer,
        &cards,
        &strict_cfg,
        "/account",
        Some("csrf-1"),
    );
    assert!(html_en.contains(r#"href="https://good.example.com/admin""#));
    assert!(!html_en.contains(r#"href="http://127.0.0.1:9000/admin""#));
    assert!(!html_en.contains("javascript:alert(1)"));
    assert!(html_en.contains(r#"data-launcher-unavailable="true""#));
    assert!(html_en.contains("Unavailable"));
    // 卡片外观只来自这份样式，漏挂时页面退化成无样式链接。
    assert!(html_en.contains(kxed_livecell::fly::APP_LAUNCHER_STYLE.source.content()));

    let html_zh = render_app_launcher_html(
        &Language::from(Locale::parse("zh-CN").unwrap()),
        &viewer,
        &[],
        &strict_cfg,
        "/account",
        None,
    );
    assert!(html_zh.contains(r#"data-launcher-empty="true""#));
    assert!(html_zh.contains("暂未分配可访问的业务应用"));

    let html_hi = render_app_launcher_html(
        &Language::from(Locale::parse("hi").unwrap()),
        &viewer,
        &[],
        &strict_cfg,
        "/account",
        None,
    );
    assert!(html_hi.contains(r#"data-launcher-empty="true""#));
    assert!(html_hi.contains("कोई एप्लिकेशन असाइन नहीं है"));
}
