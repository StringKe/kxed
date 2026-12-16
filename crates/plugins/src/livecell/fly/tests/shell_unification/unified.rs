use super::{assert_unified_head, body_html, AllowAllAuthorizer, Work};
use crate::auth::{AuthPlugin, MemoryAuthStore};
use crate::livecell::fly::tests::service::Directory;
use crate::livecell::fly::tests::support::Browser;
use crate::livecell::{FlyAccountPlugin, FlyAccounts, LivecellPlugin};
use crate::session::SessionPlugin;
use axum::body::Body;
use axum::http::{header, Request, StatusCode};
use kxed_core::testing::PluginHarness;
use kxed_livecell::fly::Panel;
use kxed_livecell::sdui::Brand;
use kxed_livecell::{HeadTag, Layout};
use serde_json::json;
use std::sync::Arc;
use tower::ServiceExt;

/// 统一壳层回归：验证 `/account` 重定向透传 query、登录与账户页自动继承宿主 Brand/Head 且无重复资源，
/// 以及登录态 `/account/*` 使用 AppLayout 渲染（保留 SubNavigation 且仅高亮一项）。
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
        login.html.contains("/panel-brand.css"),
        "inherited brand must carry its stylesheet onto the login page: {}",
        login.html
    );
    assert!(
        login.html.contains("autocomplete=\"username webauthn\"")
            && login.html.contains("autocomplete=\"current-password\"")
            && login
                .html
                .contains("data-kxed-password-toggle=\"kxed-account-0-password\""),
        "login must emit 1Password-friendly autocomplete and reveal button attributes: {}",
        login.html
    );

    // 3) 登录后访问 /account/（尾部斜杠）、/account/profile、/account/sessions、/account/tokens、/account/logout
    browser.login().await;
    let slash_req = Request::get("/account/?return_to=%2Fadmin")
        .header(
            header::COOKIE,
            browser.cookie.as_deref().unwrap_or_default(),
        )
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
    let marker = "type=\"hidden\" name=\"token_id\" value=\"";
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
        .post(
            "/account/tokens/revoke",
            &csrf2,
            &[("token_id", token_id.as_str())],
        )
        .await;
    assert!(
        revoked.status.is_redirection(),
        "POST /account/tokens/revoke under pure SSO cookie must redirect after revoke: {} {}",
        revoked.status,
        revoked.html
    );

    running.shutdown().await.unwrap();
}
