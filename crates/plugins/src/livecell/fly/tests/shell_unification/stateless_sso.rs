use super::{AllowAllAuthorizer, Work, body_html};
use crate::auth::{AuthPlugin, MemoryAuthStore};
use crate::livecell::fly::tests::service::Directory;
use crate::livecell::fly::tests::support::Browser;
use crate::livecell::{FlyAccountPlugin, FlyAccounts, FlySsoConfig, LivecellPlugin};
use crate::session::SessionPlugin;
use base64::Engine;
use kxed_core::SecretString;
use kxed_core::http::StatusCode;
use kxed_core::testing::PluginHarness;
use kxed_livecell::fly::Panel;
use kxed_livecell::fly::ops::AuditLogResource;
use kxed_livecell::sdui::Brand;
use serde_json::json;
use std::sync::Arc;

/// 回归验证（对齐 gw-hub 真实装配）：仅凭无状态 SSO Cookie 访问 `/account/*` 均返回 200 且无重定向循环，
/// 渲染 AppLayout（继承品牌与用户菜单），且无 abilities 令牌页仅说明一次完整访问权限。
#[tokio::test]
async fn stateless_sso_cookie_opens_sessions_and_tokens_without_redirect_loop() {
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

    let auth_store = Arc::new(MemoryAuthStore::new(64).unwrap());
    let mut running = PluginHarness::new()
        .config_override("audit.actor_id_type", "varchar")
        .config_override("auth.default_policy", "required")
        .config_override("auth.stateful.token_lifetime", "90d")
        .config_override("i18n.supported", json!(["en", "zh-CN"]))
        .plugin(SessionPlugin::new())
        .plugin(
            AuthPlugin::new()
                .with_store(auth_store.clone(), accounts.clone())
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
        .boot_http(kxed_core::http::Router::new(), None)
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

    // 模拟真实重启：全新空 SessionPlugin 存储 + 持久化 AuthStore（活跃会话仍在），仅凭上次签发的无状态 SSO Cookie
    // 访问 /account/* 时验证 HostProcedures 仍透传 Identity 并正常渲染 AppLayout。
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
                .with_store(auth_store, accounts2.clone())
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
        .boot_http(kxed_core::http::Router::new(), None)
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
