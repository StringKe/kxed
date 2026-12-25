//! Fly SSO 跨子域/跨端口 `form-action` CSP 自动放行测试：
//! 验证 `FlySsoConfig` 的 helper、Fly 账户登录/注册/登出页与 Livecell 面板页均自动包含允许的 SSO origin，且不放开任意域。

use super::service::Directory;
use super::sso::b64_key;
use crate::auth::{AuthPlugin, MemoryAuthStore};
use crate::livecell::{FlyAccountPlugin, FlyAccounts, FlySsoConfig, LivecellPlugin};
use crate::security::SecurityPlugin;
use crate::session::SessionPlugin;
use axum::Router;
use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use axum::routing::get;
use kxed_core::testing::PluginHarness;
use kxed_livecell::fly::Panel;
use kxed_livecell::{LiveComponent, REQUIRED_CSP, RenderCtx, RenderSsr};
use percent_encoding::{NON_ALPHANUMERIC, utf8_percent_encode};
use serde_json::json;
use std::sync::Arc;
use tower::ServiceExt;

struct SsoPanelPage;

impl LiveComponent for SsoPanelPage {
    fn render(&self, _: RenderCtx<'_>) -> impl RenderSsr {
        "sso-panel-page"
    }
}

async fn csp_of(router: &Router, path: &str, cookie: Option<&str>, expected: StatusCode) -> String {
    let mut req = Request::get(path);
    if let Some(cookie) = cookie {
        req = req.header(header::COOKIE, cookie);
    }
    let res = router
        .clone()
        .oneshot(req.body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(res.status(), expected, "{path}");
    res.headers()
        .get(header::CONTENT_SECURITY_POLICY)
        .expect("Content-Security-Policy header must be present")
        .to_str()
        .unwrap()
        .to_owned()
}

fn form_action_directive(policy: &str) -> Option<String> {
    policy.split(';').find_map(|part| {
        let trimmed = part.trim();
        trimmed
            .split_whitespace()
            .next()
            .is_some_and(|name| name.eq_ignore_ascii_case("form-action"))
            .then(|| trimmed.to_owned())
    })
}

#[test]
fn sso_form_action_helper_collects_allowed_origins_and_rejects_wildcards() {
    let disabled = FlySsoConfig::default()
        .with_login_url("https://hub.example.com/account/login")
        .with_allowed_redirect_hosts(["127.0.0.1"]);
    assert!(disabled.form_action_origins().is_empty());
    assert_eq!(disabled.apply_form_action_csp(REQUIRED_CSP), REQUIRED_CSP);

    let sso = FlySsoConfig::enabled()
        .with_login_url("https://hub.example.com:8443/account/login?from=spoke")
        .with_allowed_redirect_hosts([
            "127.0.0.1",
            "app.example.com",
            "*.corp.example.com",
            "*",
            "https://*",
            "evil.com; script-src 'unsafe-inline'",
        ]);
    let origins = sso.form_action_origins();
    assert_eq!(
        origins,
        vec![
            "https://hub.example.com:8443",
            "127.0.0.1:*",
            "app.example.com:*",
            "*.corp.example.com:*",
        ]
    );

    let extended = sso.apply_form_action_csp(REQUIRED_CSP);
    let form_action = form_action_directive(&extended).expect("form-action present");
    assert_eq!(
        form_action,
        "form-action 'self' https://hub.example.com:8443 127.0.0.1:* app.example.com:* *.corp.example.com:*"
    );
    assert!(!form_action.contains(" * "), "{form_action}");
    assert!(!form_action.contains("evil.com"), "{form_action}");
    assert!(extended.contains("script-src 'self'"), "{extended}");
    assert!(extended.contains("frame-ancestors 'none'"), "{extended}");

    // 幂等去重：重复应用不会重复拼接。
    assert_eq!(sso.apply_form_action_csp(&extended), extended);
}

#[test]
fn relative_login_url_adds_no_external_origin_and_none_is_replaced() {
    let local = FlySsoConfig::enabled().with_login_url("/account/login");
    assert!(local.form_action_origins().is_empty());

    let sso = FlySsoConfig::enabled().with_login_url("http://127.0.0.1:18001/account/login");
    let locked = "default-src 'self'; form-action 'none'; base-uri 'none'";
    assert_eq!(
        sso.apply_form_action_csp(locked),
        "default-src 'self'; form-action http://127.0.0.1:18001; base-uri 'none'"
    );
}

#[tokio::test]
async fn sso_form_action_is_applied_to_fly_account_and_panel_responses() {
    let store = Arc::new(MemoryAuthStore::new(256).unwrap());
    let directory = Arc::new(Directory::default());
    let livecell = LivecellPlugin::new();
    let accounts = Arc::new(FlyAccounts::new("/account", "/admin/work", directory).unwrap());
    Panel::new("admin", "/admin", accounts.clone())
        .page("work", "Workbench", || SsoPanelPage)
        .register(&livecell.runtime())
        .unwrap();

    let hub_sso =
        FlySsoConfig::enabled().with_allowed_redirect_hosts(["127.0.0.1", "*.corp.example.com"]);
    let app = Router::new().route("/plain", get(|| async { "ok" }));
    let mut running = PluginHarness::new()
        .config_override("app.slug", "hub")
        .config_override("app.key", b64_key(9).as_str())
        .config_override("audit.actor_id_type", "varchar")
        .config_override("session.backend", "cookie")
        .config_override("session.cookie.secure", false)
        .config_override("security.max_body_bytes", json!(4 * 1024 * 1024))
        .plugin(SecurityPlugin::new())
        .plugin(SessionPlugin::new())
        .plugin(
            AuthPlugin::new()
                .with_store(store, accounts.clone())
                .with_sessions(),
        )
        .plugin(
            FlyAccountPlugin::new(accounts)
                .with_registration()
                .with_sso(hub_sso),
        )
        .plugin(livecell)
        .boot_http(app, None)
        .await
        .unwrap();
    let router = running.http().unwrap();

    // 1. Hub 登录页与注册页响应自动放行 SSO allowed_redirect_hosts，且不放开任意域。
    for path in ["/account/login", "/account/register"] {
        let csp = csp_of(&router, path, None, StatusCode::OK).await;
        let fa = form_action_directive(&csp).expect("form-action directive");
        assert!(fa.contains("'self'"), "{path}: {fa}");
        assert!(fa.contains("127.0.0.1:*"), "{path}: {fa}");
        assert!(fa.contains("*.corp.example.com:*"), "{path}: {fa}");
        assert!(!fa.split_whitespace().any(|t| t == "*"), "{path}: {fa}");
    }

    // 2. 登录后访问登出确认页与 Livecell Panel 页，响应 CSP 均自动放行 SSO origin。
    let (_, get_cookies, _, login_html) =
        super::sso::send(&router, "GET", "/account/login", None, &[], String::new()).await;
    let init_cookie = get_cookies
        .iter()
        .rev()
        .find_map(|raw| raw.split(';').next().map(str::to_owned))
        .expect("init session cookie");
    let raw_csrf = super::sso::csrf_of(&login_html);
    let csrf = utf8_percent_encode(&raw_csrf, NON_ALPHANUMERIC);
    let (status, cookies, _, _) = super::sso::send(
        &router,
        "POST",
        "/account/login",
        Some(&init_cookie),
        &[
            (header::HOST, "127.0.0.1"),
            (header::ORIGIN, "http://127.0.0.1"),
        ],
        format!("csrf={csrf}&username=alice&password=correct-password"),
    )
    .await;
    assert_eq!(status, StatusCode::SEE_OTHER);
    let cookie = cookies
        .iter()
        .rev()
        .find_map(|raw| raw.split(';').next().map(str::to_owned))
        .expect("session cookie");

    for path in ["/account/logout", "/admin/work"] {
        let csp = csp_of(&router, path, Some(&cookie), StatusCode::OK).await;
        let fa = form_action_directive(&csp).expect("form-action directive");
        assert!(fa.contains("'self'"), "{path}: {fa}");
        assert!(fa.contains("127.0.0.1:*"), "{path}: {fa}");
        assert!(fa.contains("*.corp.example.com:*"), "{path}: {fa}");
        assert!(!fa.split_whitespace().any(|t| t == "*"), "{path}: {fa}");
    }

    // 3. 普通非 Livecell 路由保持 SecurityPlugin 默认策略不受影响。
    let plain_csp = csp_of(&router, "/plain", Some(&cookie), StatusCode::OK).await;
    assert!(plain_csp.contains("default-src 'none'"), "{plain_csp}");

    running.shutdown().await.unwrap();

    // 4. Spoke 侧配置 login_url 时，响应头同样自动包含 login_url 的精确 origin。
    let spoke_store = Arc::new(MemoryAuthStore::new(256).unwrap());
    let spoke_dir = Arc::new(Directory::default());
    let spoke_accounts = Arc::new(FlyAccounts::new("/account", "/admin/work", spoke_dir).unwrap());
    let spoke_sso = FlySsoConfig::enabled()
        .with_login_url("http://127.0.0.1:18001/account/login")
        .with_allowed_redirect_hosts(["127.0.0.1"]);
    let mut spoke = PluginHarness::new()
        .config_override("app.slug", "spoke")
        .config_override("app.key", b64_key(10).as_str())
        .config_override("audit.actor_id_type", "varchar")
        .config_override("session.backend", "cookie")
        .config_override("session.cookie.secure", false)
        .plugin(SessionPlugin::new())
        .plugin(
            AuthPlugin::new()
                .with_store(spoke_store, spoke_accounts.clone())
                .with_sessions(),
        )
        .plugin(FlyAccountPlugin::new(spoke_accounts).with_sso(spoke_sso))
        .boot_http(Router::new(), None)
        .await
        .unwrap();
    let spoke_router = spoke.http().unwrap();
    let spoke_csp = csp_of(&spoke_router, "/account/login", None, StatusCode::SEE_OTHER).await;
    let spoke_fa = form_action_directive(&spoke_csp).expect("form-action directive");
    assert!(spoke_fa.contains("http://127.0.0.1:18001"), "{spoke_fa}");
    assert!(spoke_fa.contains("127.0.0.1:*"), "{spoke_fa}");
    spoke.shutdown().await.unwrap();
}
#[tokio::test]
async fn account_page_form_action_matches_the_configured_sso_destinations() {
    use std::collections::BTreeSet;

    let cases = [
        (FlySsoConfig::default(), None),
        (FlySsoConfig::enabled(), None),
        (
            FlySsoConfig::enabled().with_login_url("/central/login"),
            None,
        ),
        (
            FlySsoConfig::enabled().with_allowed_redirect_hosts(["work.example.com"]),
            Some("work.example.com:*"),
        ),
        (
            FlySsoConfig::enabled().with_login_url("https://hub.example.com/login"),
            Some("https://hub.example.com"),
        ),
        (
            FlySsoConfig::enabled().with_login_url("https://login.example.com:8443/start?app=ui"),
            Some("https://login.example.com:8443"),
        ),
    ];
    for (index, (sso, destination)) in cases.into_iter().enumerate() {
        let (mut app, router) = super::sso::boot_cookie_app(
            "work",
            1,
            Arc::new(MemoryAuthStore::new(64).unwrap()),
            Arc::new(Directory::default()),
            sso,
        )
        .await;
        let response = router
            .oneshot(Request::get("/account/login").body(Body::empty()).unwrap())
            .await
            .unwrap();
        app.shutdown().await.unwrap();
        assert!(matches!(
            response.status(),
            StatusCode::OK | StatusCode::SEE_OTHER
        ));
        let policy = response.headers()[header::CONTENT_SECURITY_POLICY]
            .to_str()
            .unwrap();
        let directive = form_action_directive(policy).expect("form-action");
        let actual = directive
            .split_ascii_whitespace()
            .skip(1)
            .collect::<BTreeSet<_>>();
        let expected = ["'self'"]
            .into_iter()
            .chain(destination)
            .collect::<BTreeSet<_>>();
        assert_eq!(actual, expected, "case={index}");
    }
}

async fn request_with_host(
    router: &Router,
    path: &str,
    host: &str,
) -> (StatusCode, axum::http::HeaderMap, Vec<String>) {
    let req = Request::get(path).header(header::HOST, host);
    let res = router
        .clone()
        .oneshot(req.body(Body::empty()).unwrap())
        .await
        .unwrap();
    let status = res.status();
    let headers = res.headers().clone();
    let cookies = headers
        .get_all(header::SET_COOKIE)
        .iter()
        .filter_map(|value| value.to_str().ok().map(str::to_owned))
        .collect();
    (status, headers, cookies)
}

#[tokio::test]
async fn sso_csp_redirect_and_cookies_stay_on_livecell_admin_hosts() {
    let store = Arc::new(MemoryAuthStore::new(256).unwrap());
    let directory = Arc::new(Directory::default());
    let livecell = LivecellPlugin::new().with_hosts(["admin.example"]);
    let accounts = Arc::new(FlyAccounts::new("/account", "/admin/work", directory).unwrap());
    Panel::new("admin", "/admin", accounts.clone())
        .page("work", "Workbench", || SsoPanelPage)
        .register(&livecell.runtime())
        .unwrap();
    let sso = FlySsoConfig::enabled()
        .with_login_url("https://hub.example.com/account/login")
        .with_allowed_redirect_hosts(["admin.example", "*.corp.example.com"]);
    let app = Router::new()
        .route("/", get(|| async { "<html><body>public</body></html>" }))
        .route(
            "/private",
            get(|| async { kxed_core::AppErr::unauthorized() }),
        );
    let mut running = PluginHarness::new()
        .config_override("app.slug", "hub")
        .config_override("app.key", b64_key(21).as_str())
        .config_override("audit.actor_id_type", "varchar")
        .config_override("session.backend", "cookie")
        .config_override("session.cookie.secure", false)
        .config_override("security.max_body_bytes", json!(4 * 1024 * 1024))
        .plugin(SecurityPlugin::new())
        .plugin(SessionPlugin::new())
        .plugin(
            AuthPlugin::new()
                .with_store(store, accounts.clone())
                .with_sessions(),
        )
        .plugin(FlyAccountPlugin::new(accounts).with_sso(sso))
        .plugin(livecell)
        .boot_http(app, None)
        .await
        .unwrap();
    let router = running.http().unwrap();

    let (status, headers, cookies) =
        request_with_host(&router, "/account/login", "admin.example").await;
    assert_eq!(status, StatusCode::SEE_OTHER);
    let location = headers
        .get(header::LOCATION)
        .expect("admin SSO redirect")
        .to_str()
        .unwrap();
    assert!(
        location.starts_with("https://hub.example.com/account/login"),
        "{location}"
    );
    let admin_csp = headers
        .get(header::CONTENT_SECURITY_POLICY)
        .expect("admin login CSP")
        .to_str()
        .unwrap()
        .to_owned();
    assert!(admin_csp.contains("https://hub.example.com"), "{admin_csp}");
    assert!(cookies.iter().all(|c| !c.contains("Domain=site.example")));

    for host in ["site.example", "ops.internal"] {
        let (_, headers, cookies) = request_with_host(&router, "/", host).await;
        if let Some(csp) = headers.get(header::CONTENT_SECURITY_POLICY) {
            let csp = csp.to_str().unwrap();
            assert!(!csp.contains("hub.example.com"), "{host}: {csp}");
            assert!(!csp.contains("*.corp.example.com"), "{host}: {csp}");
        }
        assert!(cookies.is_empty(), "{host} must not receive admin cookies");

        for path in ["/account/login", "/account/register", "/account/logout"] {
            let (status, headers, cookies) = request_with_host(&router, path, host).await;
            if path == "/account/login" {
                assert_eq!(status, StatusCode::NOT_FOUND, "{host}{path}");
            }
            assert!(headers.get(header::LOCATION).is_none(), "{host}{path}");
            if let Some(csp) = headers.get(header::CONTENT_SECURITY_POLICY) {
                assert!(
                    !csp.to_str().unwrap().contains("hub.example.com"),
                    "{host}{path}"
                );
            }
            assert!(cookies.is_empty(), "{host}{path}");
        }

        let req = Request::get("/private")
            .header(header::HOST, host)
            .header(header::ACCEPT, "text/html");
        let res = router
            .clone()
            .oneshot(req.body(Body::empty()).unwrap())
            .await
            .unwrap();
        let loc = res
            .headers()
            .get(header::LOCATION)
            .and_then(|v| v.to_str().ok())
            .map(str::to_owned);
        assert_eq!(
            res.status(),
            StatusCode::UNAUTHORIZED,
            "{host} /private location={loc:?}"
        );
    }
    running.shutdown().await.unwrap();
}
