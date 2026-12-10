use super::service::Directory;
use super::support::Browser;
use crate::auth::{AuthPlugin, MemoryAuthStore};
use crate::livecell::{FlyAccountPlugin, FlyAccounts, FlySsoConfig, LivecellPlugin};
use crate::session::SessionPlugin;
use axum::body::Body;
use axum::http::{header, Request, StatusCode};
use kxed_core::auth::{
    Authorizer, AuthzDecision, AuthzError, AuthzRequest, FilterPlan, FilterRequest,
};
use kxed_core::testing::PluginHarness;
use kxed_livecell::fly::Panel;
use kxed_livecell::sdui::Brand;
use kxed_livecell::{HeadTag, Html, Layout, LiveComponent, RenderCtx};
use serde_json::json;
use std::sync::Arc;
use tower::ServiceExt;

struct Work;

impl LiveComponent for Work {
    fn render(&self, _ctx: RenderCtx<'_>) -> Html {
        Html::text("work")
    }
}

struct AllowAllAuthorizer;

impl Authorizer for AllowAllAuthorizer {
    fn authorize<'a>(
        &'a self,
        _req: &'a AuthzRequest,
    ) -> std::pin::Pin<
        Box<dyn std::future::Future<Output = Result<AuthzDecision, AuthzError>> + Send + 'a>,
    > {
        Box::pin(async { Ok(AuthzDecision::allow(vec![], 0)) })
    }

    fn inspect<'a>(
        &'a self,
        _req: &'a AuthzRequest,
    ) -> std::pin::Pin<
        Box<dyn std::future::Future<Output = Result<AuthzDecision, AuthzError>> + Send + 'a>,
    > {
        Box::pin(async { Ok(AuthzDecision::allow(vec![], 0)) })
    }

    fn plan_filter<'a>(
        &'a self,
        _req: &'a FilterRequest,
    ) -> std::pin::Pin<
        Box<dyn std::future::Future<Output = Result<FilterPlan, AuthzError>> + Send + 'a>,
    > {
        Box::pin(async { Ok(FilterPlan::AllowAll) })
    }
}

/// 统一壳层回归验证：
/// 1. `GET /account` 与 `GET /account/?return_to=...` 302 跳转 `/account/profile` 并透传 query；
/// 2. 未调用 `with_account_brand` 时，`/account/login`、`/account/profile`、`/account/sessions`、`/account/tokens`、`/account/logout`
///    全部自动继承宿主 `Panel::brand(...)`、`<link rel="icon">`、`title_suffix`、`with_head` meta 且无重复 `theme.js`/`style.css`；
/// 3. 登录态 `/account/profile`、`/account/sessions`、`/account/tokens` 直接渲染在宿主 `PanelFrame` 完整 `PanelLayout` 中
///    （含宿主侧栏菜单与 `SubNavigation`，无多余「返回后台」按钮，且每页仅高亮 1 个导航项）。
#[tokio::test]
async fn account_pages_unify_shell_brand_head_and_root_redirect() {
    let directory = Arc::new(Directory::default());
    let accounts =
        Arc::new(FlyAccounts::new("/account", "/admin", directory).expect("valid accounts"));
    let layout = Layout::new()
        .with_favicon("/assets/acme.svg")
        .with_title_suffix("Acme Console")
        .with_head(|head| {
            head.push(HeadTag::meta_name("x-console", "unified"));
        });
    let livecell = LivecellPlugin::new().with_layout(layout);
    let runtime = livecell.runtime();

    let mut running = PluginHarness::new()
        .config_override("audit.actor_id_type", "varchar")
        .config_override("auth.default_policy", "required")
        .config_override("auth.stateful.token_lifetime", "90d")
        .config_override("i18n.supported", json!(["en", "zh-CN"]))
        .plugin(SessionPlugin::new())
        .plugin(
            AuthPlugin::new()
                .with_store(MemoryAuthStore::new(64).unwrap(), accounts.clone())
                .with_authorizer(Arc::new(AllowAllAuthorizer))
                .with_sessions(),
        )
        .plugin(
            FlyAccountPlugin::new(accounts.clone())
                .with_api_tokens(Vec::new())
                .with_panels_ctx(move |accounts, _ctx| {
                    Panel::new("admin", "/admin", accounts)
                        .brand(Brand::make("Acme Admin").url("/admin"))
                        .page("", "Workbench", || Work)
                        .authorized_page(
                            "/secure",
                            "Secure Ops",
                            || Work,
                            |viewer| async move {
                                viewer
                                    .can_action("ops.manage")
                                    .await
                                    .map_err(|err| err.to_string())
                            },
                        )
                        .timezone_switcher(kxed_livecell::fly::panel::TimezoneSwitcher::new())
                        .register(&runtime)?;
                    Ok(())
                }),
        )
        .plugin(livecell)
        .boot_http(axum::Router::new(), None)
        .await
        .expect("boot unified shell app");

    let router = running.http().expect("http router");

    // 1) GET /account 与带 query 均 302 到 /account/profile 并保留 query
    let root_resp = router
        .clone()
        .oneshot(Request::get("/account").body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(root_resp.status(), StatusCode::FOUND);
    assert_eq!(
        root_resp
            .headers()
            .get(header::LOCATION)
            .and_then(|v| v.to_str().ok()),
        Some("/account/profile")
    );

    let root_query_resp = router
        .clone()
        .oneshot(
            Request::get("/account?return_to=%2Fadmin")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(root_query_resp.status(), StatusCode::FOUND);
    assert_eq!(
        root_query_resp
            .headers()
            .get(header::LOCATION)
            .and_then(|v| v.to_str().ok()),
        Some("/account/profile?return_to=%2Fadmin")
    );

    let mut browser = Browser {
        router: router.clone(),
        cookie: None,
    };

    // 2) 未登录访问 /account/login：继承宿主 Panel Brand、favicon、title_suffix、PageHead meta，且无重复 theme.js/style.css
    let login = browser.get("/account/login").await;
    assert_eq!(login.status, StatusCode::OK, "{}", login.html);
    assert_unified_head(&login.html, "Sign in · Acme Console", false);
    assert!(
        login.html.contains("Acme Admin"),
        "login must inherit host Panel brand: {}",
        login.html
    );
    assert!(
        login.html.contains("autocomplete=\"username webauthn\"")
            && login.html.contains("autocomplete=\"current-password\"")
            && login.html.contains("tabindex=\"-1\""),
        "login must emit 1Password-friendly autocomplete and reveal button attributes: {}",
        login.html
    );

    // 3) 登录后访问 /account/（尾部斜杠）、/account/profile、/account/sessions、/account/tokens、/account/logout
    browser.login().await;
    let slash_req = Request::get("/account/?return_to=%2Fadmin")
        .header(header::COOKIE, browser.cookie.as_deref().unwrap_or_default())
        .body(Body::empty())
        .unwrap();
    let slash_reply = router.clone().oneshot(slash_req).await.unwrap();
    assert!(
        slash_reply.status().is_redirection(),
        "trailing slash should redirect: {}",
        slash_reply.status()
    );
    assert_eq!(
        slash_reply
            .headers()
            .get(header::LOCATION)
            .and_then(|v| v.to_str().ok()),
        Some("/account?return_to=%2Fadmin")
    );
    for (path, expected_title) in [
        ("/account/profile", "Profile · Acme Console"),
        ("/account/sessions", "Active sessions · Acme Console"),
        ("/account/tokens", "API tokens · Acme Console"),
    ] {
        let reply = browser.get(path).await;
        assert_eq!(reply.status, StatusCode::OK, "{path}: {}", reply.html);
        assert_unified_head(&reply.html, expected_title, true);
        assert!(
            reply.html.contains("data-kxed-layout=\"app\""),
            "{path} must render with AppLayout: {}",
            reply.html
        );
        assert!(
            reply.html.contains("Acme Admin"),
            "{path} must inherit host Panel brand: {}",
            reply.html
        );
        let body = body_html(&reply.html);
        assert!(
            !body.contains("kxed-panel-sidebar") && !body.contains("kxed-panel-toggle"),
            "{path} must NOT render business sidebar or hamburger toggle in body: {}",
            body
        );
        assert!(
            reply.html.contains("kxed-app-back") && reply.html.contains("kxed-user-menu"),
            "{path} must render compact back-to-panel link and user menu in topbar: {}",
            reply.html
        );
        assert!(
            reply.html.contains("kxed-theme-switch")
                && reply.html.contains("kxed-timezone-switch")
                && reply.html.contains("kxed-subnav"),
            "{path} must retain theme switch, timezone switch and centered SubNavigation: {}",
            reply.html
        );
        assert_eq!(
            reply.html.matches("aria-current=\"page\"").count(),
            1,
            "{path} must highlight exactly one active nav item: {}",
            reply.html
        );
        if path == "/account/profile" {
            assert!(
                !reply.html.contains("Manage active sessions")
                    && !reply.html.contains("Manage API tokens")
                    && !reply.html.contains("least-privilege"),
                "profile page must not duplicate top sub-navigation with jump cards: {}",
                reply.html
            );
            assert!(
                reply.html.contains("data-1p-ignore=\"true\"")
                    && reply.html.contains("autocomplete=\"new-password\""),
                "profile page must mark non-credential inputs data-1p-ignore and password change inputs new-password: {}",
                reply.html
            );
        }
        if path == "/account/tokens" {
            assert!(
                reply.html.contains("<select")
                    && reply.html.contains("id=\"kxed-fly-pat-expiry\"")
                    && reply.html.contains("class=\"kxed-select\""),
                "tokens page expiry must render native styled select control: {}",
                reply.html
            );
            assert!(
                reply.html.contains("id=\"kxed-fly-pat-name\"")
                    && reply.html.contains("data-1p-ignore=\"true\""),
                "tokens page name input must include data-1p-ignore=\"true\": {}",
                reply.html
            );
        }
    }

    let logout = browser.get("/account/logout").await;
    assert_eq!(logout.status, StatusCode::OK, "{}", logout.html);
    assert_unified_head(&logout.html, "Sign out · Acme Console", false);
    assert!(
        logout.html.contains("Acme Admin"),
        "logout must inherit host Panel brand: {}",
        logout.html
    );

    // 在纯 SSO Cookie 状态下继续执行 POST /account/tokens 签发与 POST /account/tokens/revoke 吊销闭环
    let tokens_get = browser.get("/account/tokens").await;
    assert_eq!(tokens_get.status, StatusCode::OK, "{}", tokens_get.html);
    let csrf = tokens_get.csrf();
    let issued = browser
        .post(
            "/account/tokens",
            &csrf,
            &[("name", "SSO-Only CLI"), ("expires_in_days", "30")],
        )
        .await;
    assert_eq!(
        issued.status,
        StatusCode::OK,
        "POST /account/tokens under pure SSO cookie must succeed (not 401): {}",
        issued.html
    );
    assert!(
        issued.html.contains("kxt2_") && issued.html.contains("SSO-Only CLI"),
        "POST /account/tokens under pure SSO cookie must reveal issued token: {}",
        issued.html
    );
    let marker = "name=\"token_id\" type=\"hidden\" value=\"";
    let start = issued
        .html
        .find(marker)
        .map(|i| i + marker.len())
        .expect("issued page must render revoke token_id");
    let end = issued.html[start..]
        .find('"')
        .map(|i| start + i)
        .expect("token_id closing quote");
    let token_id = issued.html[start..end].to_owned();
    let csrf2 = issued.csrf();
    let revoked = browser
        .post("/account/tokens/revoke", &csrf2, &[("token_id", token_id.as_str())])
        .await;
    assert!(
        revoked.status.is_redirection(),
        "POST /account/tokens/revoke under pure SSO cookie must redirect after revoke: {} {}",
        revoked.status,
        revoked.html
    );

    running.shutdown().await.unwrap();
}

/// 回归验证（对齐 gw-hub 真实装配）：仅凭无状态 SSO Cookie（丢弃 session cookie）+
/// 宿主 Panel 含 procedure 驱动的 `AuditLogResource` 与 `viewer.can_action` 守卫页面，
/// 访问 `/account/profile`、`/account/sessions` 与 `/account/tokens` 均返回 200，
/// 且真实渲染出宿主 Panel 侧栏（含 Workbench / Secure Ops / Audit logs）与顶栏用户菜单，
/// 同时无 abilities 令牌页不重复显示「完整访问权限」说明。
#[tokio::test]
async fn stateless_sso_cookie_opens_sessions_and_tokens_without_redirect_loop() {
    use base64::Engine;
    use kxed_core::SecretString;
    use kxed_livecell::fly::ops::AuditLogResource;

    let directory = Arc::new(Directory::default());
    let accounts =
        Arc::new(FlyAccounts::new("/account", "/admin", directory).expect("valid accounts"));
    let raw_key: Vec<u8> = (0u8..64u8)
        .map(|i| i.wrapping_mul(37).wrapping_add(11))
        .collect();
    let shared_key = base64::engine::general_purpose::STANDARD.encode(raw_key);
    let sso = FlySsoConfig::enabled()
        .with_stateless(true)
        .with_cookie_name("growth_admin_session")
        .with_cookie_key(SecretString::from(shared_key.clone()));
    let livecell = LivecellPlugin::new();
    let runtime = livecell.runtime();

    let mut running = PluginHarness::new()
        .config_override("audit.actor_id_type", "varchar")
        .config_override("auth.default_policy", "required")
        .config_override("auth.stateful.token_lifetime", "90d")
        .config_override("i18n.supported", json!(["en", "zh-CN"]))
        .plugin(SessionPlugin::new())
        .plugin(
            AuthPlugin::new()
                .with_store(MemoryAuthStore::new(64).unwrap(), accounts.clone())
                .with_authorizer(Arc::new(AllowAllAuthorizer))
                .with_sessions(),
        )
        .plugin(
            FlyAccountPlugin::new(accounts.clone())
                .with_sso(sso)
                .with_api_tokens(Vec::new())
                .with_panels_ctx(move |accounts, _ctx| {
                    Panel::new("admin", "/admin", accounts)
                        .brand(Brand::make("Growth Hub").url("/admin"))
                        .page("", "Workbench", || Work)
                        .authorized_page(
                            "/secure",
                            "Secure Ops",
                            || Work,
                            |viewer| async move {
                                viewer
                                    .can_action("ops.manage")
                                    .await
                                    .map_err(|err| err.to_string())
                            },
                        )
                        .resource(AuditLogResource::new())
                        .timezone_switcher(kxed_livecell::fly::panel::TimezoneSwitcher::new())
                        .register(&runtime)?;
                    Ok(())
                }),
        )
        .plugin(livecell)
        .boot_http(axum::Router::new(), None)
        .await
        .expect("boot sso app");

    let router = running.http().expect("http router");
    let mut browser = Browser {
        router: router.clone(),
        cookie: None,
    };
    browser.login().await;

    // 仅保留无状态 SSO cookie（模拟重启后本地 session 失效，只剩 growth_admin_session）。
    let sso_only = browser
        .cookie
        .as_deref()
        .expect("login must set cookies")
        .split(';')
        .map(str::trim)
        .find(|pair| pair.starts_with("growth_admin_session="))
        .expect("login must set growth_admin_session cookie")
        .to_owned();
    browser.cookie = Some(sso_only.clone());

    for path in ["/account/profile", "/account/sessions", "/account/tokens"] {
        let reply = browser.get(path).await;
        assert_eq!(
            reply.status,
            StatusCode::OK,
            "{path} with stateless SSO cookie only must return 200 (not redirect loop): {}",
            reply.html
        );
        let body = body_html(&reply.html);
        assert!(
            body.contains("data-kxed-layout=\"app\"")
                && !body.contains("kxed-panel-sidebar")
                && !body.contains("kxed-panel-toggle"),
            "{path} must render with AppLayout without business sidebar or toggle: {}",
            body
        );
        assert!(
            reply.html.contains("Growth Hub")
                && reply.html.contains("kxed-app-back")
                && reply.html.contains("kxed-subnav")
                && reply.html.contains("kxed-user-menu"),
            "{path} must inherit host Panel brand, back link, subnav and user menu in topbar: {}",
            reply.html
        );
        if path == "/account/tokens" {
            assert_eq!(
                reply.html.matches("full access").count(),
                1,
                "/account/tokens must state full-access explanation only once: {}",
                reply.html
            );
        }
    }

    // 在纯 SSO Cookie 状态下继续执行 POST /account/tokens 签发与 POST /account/tokens/revoke 吊销闭环
    let tokens_get = browser.get("/account/tokens").await;
    assert_eq!(tokens_get.status, StatusCode::OK, "{}", tokens_get.html);
    let csrf = tokens_get.csrf();
    let issued = browser
        .post(
            "/account/tokens",
            &csrf,
            &[("name", "SSO-Only CLI"), ("expires_in_days", "30")],
        )
        .await;
    assert_eq!(
        issued.status,
        StatusCode::OK,
        "POST /account/tokens under pure SSO cookie must succeed (not 401): {}",
        issued.html
    );
    assert!(
        issued.html.contains("kxt2_") && issued.html.contains("SSO-Only CLI"),
        "POST /account/tokens under pure SSO cookie must reveal issued token: {}",
        issued.html
    );
    let marker = "name=\"token_id\" type=\"hidden\" value=\"";
    let start = issued
        .html
        .find(marker)
        .map(|i| i + marker.len())
        .expect("issued page must render revoke token_id");
    let end = issued.html[start..]
        .find('"')
        .map(|i| start + i)
        .expect("token_id closing quote");
    let token_id = issued.html[start..end].to_owned();
    let csrf2 = issued.csrf();
    let revoked = browser
        .post("/account/tokens/revoke", &csrf2, &[("token_id", token_id.as_str())])
        .await;
    assert!(
        revoked.status.is_redirection(),
        "POST /account/tokens/revoke under pure SSO cookie must redirect after revoke: {} {}",
        revoked.status,
        revoked.html
    );

    running.shutdown().await.unwrap();

    // 模拟真实重启：全新空 Session/AuthStore 实例，仅凭上次签发的无状态 SSO Cookie
    // 访问 /account/* 时 viewer.auth_session() 必为 None，验证 HostProcedures 仍透传 Identity
    // 让 ops.audit_log.access (ctx.auth().principal()) 判定通过并渲染侧栏「Audit logs」。
    let directory2 = Arc::new(Directory::default());
    let accounts2 =
        Arc::new(FlyAccounts::new("/account", "/admin", directory2).expect("valid accounts"));
    let sso2 = FlySsoConfig::enabled()
        .with_stateless(true)
        .with_cookie_name("growth_admin_session")
        .with_cookie_key(SecretString::from(shared_key));
    let livecell2 = LivecellPlugin::new();
    let runtime2 = livecell2.runtime();
    let mut restarted = PluginHarness::new()
        .config_override("audit.actor_id_type", "varchar")
        .config_override("auth.default_policy", "required")
        .config_override("auth.stateful.token_lifetime", "90d")
        .config_override("i18n.supported", json!(["en", "zh-CN"]))
        .plugin(SessionPlugin::new())
        .plugin(
            AuthPlugin::new()
                .with_store(MemoryAuthStore::new(64).unwrap(), accounts2.clone())
                .with_authorizer(Arc::new(AllowAllAuthorizer))
                .with_sessions(),
        )
        .plugin(
            FlyAccountPlugin::new(accounts2.clone())
                .with_sso(sso2)
                .with_api_tokens(Vec::new())
                .with_panels_ctx(move |accounts, _ctx| {
                    Panel::new("admin", "/admin", accounts)
                        .brand(Brand::make("Growth Hub").url("/admin"))
                        .page("", "Workbench", || Work)
                        .authorized_page(
                            "/secure",
                            "Secure Ops",
                            || Work,
                            |viewer| async move {
                                viewer
                                    .can_action("ops.manage")
                                    .await
                                    .map_err(|err| err.to_string())
                            },
                        )
                        .resource(AuditLogResource::new())
                        .register(&runtime2)?;
                    Ok(())
                }),
        )
        .plugin(livecell2)
        .boot_http(axum::Router::new(), None)
        .await
        .expect("boot restarted sso app");

    let mut browser2 = Browser {
        router: restarted.http().expect("restarted http router"),
        cookie: Some(sso_only),
    };
    for path in ["/account/profile", "/account/sessions", "/account/tokens"] {
        let reply = browser2.get(path).await;
        assert_eq!(
            reply.status,
            StatusCode::OK,
            "restarted {path} with pure SSO cookie must return 200: {}",
            reply.html
        );
        let body = body_html(&reply.html);
        assert!(
            body.contains("data-kxed-layout=\"app\"")
                && !body.contains("kxed-panel-sidebar")
                && !body.contains("kxed-panel-toggle")
                && body.contains("Growth Hub")
                && body.contains("kxed-user-menu"),
            "restarted {path} with pure SSO cookie must render AppLayout with host brand and user menu without sidebar: {}",
            body
        );
    }
    restarted.shutdown().await.unwrap();
}

#[tokio::test]
async fn account_app_layout_renders_launcher_trigger_for_host_panel_and_standalone_fallback() {
    // 1) 宿主 Panel 命中路径（PanelFrame::render_app_page）：通过 FlyAccountPlugin::with_app_launcher 透传到 /account/* AppLayout 顶栏。
    let directory = Arc::new(Directory::default());
    let accounts =
        Arc::new(FlyAccounts::new("/account", "/admin", directory).expect("valid accounts"));
    let livecell = LivecellPlugin::new();
    let runtime = livecell.runtime();

    let mut host_app = PluginHarness::new()
        .config_override("audit.actor_id_type", "varchar")
        .config_override("auth.default_policy", "required")
        .config_override("auth.stateful.token_lifetime", "90d")
        .plugin(SessionPlugin::new())
        .plugin(
            AuthPlugin::new()
                .with_store(MemoryAuthStore::new(64).unwrap(), accounts.clone())
                .with_authorizer(Arc::new(AllowAllAuthorizer))
                .with_sessions(),
        )
        .plugin(
            FlyAccountPlugin::new(accounts.clone())
                .with_app_launcher("https://hub.example.com/apps")
                .with_panels_ctx(move |accounts, _ctx| {
                    Panel::new("admin", "/admin", accounts)
                        .brand(Brand::make("Acme Admin").url("/admin"))
                        .page("", "Workbench", || Work)
                        .register(&runtime)?;
                    Ok(())
                }),
        )
        .plugin(livecell)
        .boot_http(axum::Router::new(), None)
        .await
        .expect("boot host panel launcher app");

    let mut host_browser = Browser {
        router: host_app.http().expect("host http router"),
        cookie: None,
    };
    host_browser.login().await;
    for path in ["/account/profile", "/account/sessions"] {
        let reply = host_browser.get(path).await;
        assert_eq!(reply.status, StatusCode::OK, "{path}: {}", reply.html);
        let body = body_html(&reply.html);
        assert!(
            body.contains("data-kxed-layout=\"app\"")
                && body.contains("kxed-launcher-trigger")
                && body.contains("href=\"https://hub.example.com/apps\""),
            "host panel {path} AppLayout must render 9-dot launcher trigger: {body}"
        );
    }
    host_app.shutdown().await.unwrap();

    // 2) 无 Panel 降级路径（pages.rs）：FlyAccounts::with_app_launcher 直接注入独立 AppLayout 顶栏。
    let standalone_dir = Arc::new(Directory::default());
    let standalone_accounts = Arc::new(
        FlyAccounts::new("/account", "/admin", standalone_dir)
            .expect("valid standalone accounts")
            .with_app_launcher("https://hub.example.com/standalone"),
    );

    let mut standalone_app = PluginHarness::new()
        .config_override("audit.actor_id_type", "varchar")
        .config_override("auth.default_policy", "required")
        .config_override("auth.stateful.token_lifetime", "90d")
        .plugin(SessionPlugin::new())
        .plugin(
            AuthPlugin::new()
                .with_store(
                    MemoryAuthStore::new(64).unwrap(),
                    standalone_accounts.clone(),
                )
                .with_authorizer(Arc::new(AllowAllAuthorizer))
                .with_sessions(),
        )
        .plugin(FlyAccountPlugin::new(standalone_accounts.clone()))
        .plugin(LivecellPlugin::new())
        .boot_http(axum::Router::new(), None)
        .await
        .expect("boot standalone launcher app");

    let mut standalone_browser = Browser {
        router: standalone_app.http().expect("standalone http router"),
        cookie: None,
    };
    standalone_browser.login().await;
    let reply = standalone_browser.get("/account/profile").await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.html);
    let body = body_html(&reply.html);
    assert!(
        body.contains("data-kxed-layout=\"app\"")
            && body.contains("kxed-launcher-trigger")
            && body.contains("href=\"https://hub.example.com/standalone\""),
        "standalone /account/profile AppLayout must render 9-dot launcher trigger: {body}"
    );
    standalone_app.shutdown().await.unwrap();
}

fn body_html(html: &str) -> &str {
    html.split_once("<body").map_or(html, |(_, rest)| rest)
}

fn assert_unified_head(html: &str, expected_title: &str, expect_runtime: bool) {
    assert!(
        html.contains(&format!("<title>{expected_title}</title>")),
        "missing title {expected_title}: {html}"
    );
    assert!(
        html.contains("href=\"/assets/acme.svg\"") && html.contains("rel=\"icon\""),
        "missing host favicon: {html}"
    );
    assert!(
        html.contains("name=\"x-console\"") && html.contains("content=\"unified\""),
        "missing Layout::with_head meta: {html}"
    );
    assert_eq!(
        html.matches("/theme.js\"").count(),
        1,
        "theme.js must be loaded exactly once: {html}"
    );
    assert_eq!(
        html.matches("/style.css\"").count(),
        1,
        "style.css must be loaded exactly once: {html}"
    );
    if expect_runtime {
        assert_eq!(
            html.matches("/runtime.js\"").count(),
            1,
            "runtime.js must be loaded once for PanelFrame pages: {html}"
        );
    } else {
        assert_eq!(
            html.matches("/runtime.js\"").count(),
            0,
            "single-task auth pages should not load runtime.js: {html}"
        );
    }
}
