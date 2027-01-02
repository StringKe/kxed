//! Hub（同时启用 stateful `AuthSessions` + 无状态 SSO Cookie）被吊销会话端到端安全回归测试：
//! 验证设备 1 吊销设备 2 后，设备 2 携带旧 session Cookie + 旧 SSO Cookie 访问 `/admin` 与全部受保护账户页时，
//! 一律清掉全部 Cookie 并 303 重定向回登录页、不返回 200 泄露数据或停在 403；同时校验有效会话无权 403、AJAX/JSON 401/403 与登录页无循环。

use super::service::Directory;
use super::support::Browser;
use crate::auth::{AppCtxAuth, AuthPlugin, MemoryAuthStore, MemoryPasskeyStore, PasskeyConfig};
use crate::livecell::{FlyAccountPlugin, FlyAccounts, FlySsoConfig, LivecellPlugin};
use crate::session::SessionPlugin;
use base64::Engine;
use kxed_core::SecretString;
use kxed_core::http::Router;
use kxed_core::http::body::Body;
use kxed_core::http::{Request, StatusCode, header};
use kxed_core::testing::{PluginHarness, RunningPluginHarness};
use kxed_livecell::fly::Panel;
use kxed_livecell::{LiveComponent, RenderCtx, RenderSsr};
use serde_json::json;
use std::sync::Arc;

const SSO_COOKIE: &str = "kxed_sso";
const SESSION_COOKIE: &str = "hub_session";

struct AdminHome;
impl LiveComponent for AdminHome {
    fn render(&self, _: RenderCtx<'_>) -> impl RenderSsr {
        "hub-admin-secret-body"
    }
}

async fn boot_hub(default_policy: &str) -> (RunningPluginHarness, Router) {
    let accounts = Arc::new(
        FlyAccounts::new("/account", "/admin", Arc::new(Directory::default()))
            .expect("valid accounts"),
    );
    let raw_key: Vec<u8> = (0u8..64u8)
        .map(|i| i.wrapping_mul(41).wrapping_add(7))
        .collect();
    let sso = FlySsoConfig::enabled()
        .with_stateless(true)
        .with_cookie_name(SSO_COOKIE)
        .with_cookie_key(SecretString::from(
            base64::engine::general_purpose::STANDARD.encode(raw_key),
        ));
    let passkey_cfg =
        PasskeyConfig::new("localhost", "http://localhost:8080").with_rp_name("kxed hub test");
    let livecell = LivecellPlugin::new();
    let runtime = livecell.runtime();

    let running = PluginHarness::new()
        .config_override("audit.actor_id_type", "varchar")
        .config_override("auth.default_policy", default_policy)
        .config_override("auth.stateful.token_lifetime", "90d")
        .config_override("session.cookie.name", SESSION_COOKIE)
        .config_override("session.cookie.secure", false)
        .config_override("i18n.supported", json!(["en", "zh-CN"]))
        .plugin(SessionPlugin::new())
        .plugin(
            AuthPlugin::new()
                .with_store(MemoryAuthStore::new(64).unwrap(), accounts.clone())
                .with_sessions(),
        )
        .plugin(
            FlyAccountPlugin::new(accounts)
                .with_sso(sso)
                .with_api_tokens(Vec::new())
                .with_passkeys(passkey_cfg, MemoryPasskeyStore::new())
                .expect("valid passkeys")
                .with_panels_ctx(move |accounts, _ctx| {
                    Panel::new("admin", "/admin", accounts)
                        .page("", "Admin Home", || AdminHome)
                        .register(&runtime)?;
                    Ok(())
                }),
        )
        .plugin(livecell)
        .boot_http(
            Router::new().route(
                "/admin/forbidden",
                kxed_core::http::router::get(|| async { StatusCode::FORBIDDEN }),
            ),
            None,
        )
        .await
        .expect("boot hub");
    let router = running.http().expect("http router");
    (running, router)
}

async fn send_nav(
    router: &Router,
    uri: &str,
    cookie: &str,
    accept: &str,
    extra: &[(&str, &str)],
) -> (StatusCode, Option<String>, Vec<String>, String) {
    let mut builder = Request::builder()
        .method("GET")
        .uri(uri)
        .header(header::ACCEPT, accept)
        .header(header::COOKIE, cookie);
    for (k, v) in extra {
        builder = builder.header(*k, *v);
    }
    let resp = router
        .clone()
        .call_oneshot(builder.body(Body::empty()).unwrap())
        .await;
    let status = resp.status();
    let location = resp
        .headers()
        .get(header::LOCATION)
        .and_then(|v| v.to_str().ok())
        .map(str::to_owned);
    let set_cookies = resp
        .headers()
        .get_all(header::SET_COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .map(str::to_owned)
        .collect();
    let bytes = kxed_core::http::body::to_bytes(resp.into_body(), 1024 * 1024)
        .await
        .unwrap();
    (
        status,
        location,
        set_cookies,
        String::from_utf8(bytes.to_vec()).unwrap(),
    )
}

fn has_removal_cookie(set_cookies: &[String], name: &str) -> bool {
    let prefix = format!("{name}=");
    set_cookies.iter().any(|c| {
        c.starts_with(&prefix)
            && (c.to_ascii_lowercase().contains("max-age=0") || c.contains("1970"))
    })
}

fn extract_cookie(jar: &str, name: &str) -> String {
    let prefix = format!("{name}=");
    jar.split(';')
        .map(str::trim)
        .find(|p| p.starts_with(&prefix))
        .unwrap_or_else(|| panic!("missing cookie {name} in {jar}"))
        .to_owned()
}

fn assert_no_leak(body: &str, uri: &str, dev1_sid: &str, dev2_sid: &str) {
    for secret in [
        "Alice",
        "alice",
        "hub-admin-secret-body",
        dev1_sid,
        dev2_sid,
        "127.0.0.1",
    ] {
        assert!(!body.contains(secret), "{uri} leaked `{secret}`: {body}");
    }
}

async fn verify_revoked_device_cannot_leak(default_policy: &str, expected_api_status: StatusCode) {
    let (mut running, router) = boot_hub(default_policy).await;
    let nav = [("sec-fetch-mode", "navigate")];

    // 用户 A 登录设备 1 和设备 2，两台设备均拿到 session Cookie + SSO Cookie
    let mut dev1 = Browser {
        router: router.clone(),
        cookie: None,
    };
    assert_eq!(dev1.login().await.status, StatusCode::SEE_OTHER);
    let dev1_jar = dev1.cookie.clone().expect("dev1 cookies");
    assert!(
        dev1_jar.contains(&format!("{SESSION_COOKIE}="))
            && dev1_jar.contains(&format!("{SSO_COOKIE}="))
    );

    let mut dev2 = Browser {
        router: router.clone(),
        cookie: None,
    };
    assert_eq!(dev2.login().await.status, StatusCode::SEE_OTHER);
    let dev2_jar = dev2.cookie.clone().expect("dev2 cookies");
    let dev2_sso_only = extract_cookie(&dev2_jar, SSO_COOKIE);
    assert!(dev2_jar.contains(&format!("{SESSION_COOKIE}=")));

    for path in [
        "/admin",
        "/account/profile",
        "/account/sessions",
        "/account/tokens",
        "/account/passkeys",
    ] {
        let (status, _, _, _) = send_nav(
            &router,
            path,
            &dev2_jar,
            "text/html,application/xhtml+xml",
            &nav,
        )
        .await;
        assert_eq!(
            status,
            StatusCode::OK,
            "pre-revoke {path} ({default_policy})"
        );
    }

    // 设备 1 通过 /account/sessions 吊销设备 2
    let auth = running.app().auth_sessions().unwrap();
    let all_sessions = auth.sessions("alice").await.unwrap();
    assert_eq!(all_sessions.len(), 2);
    let sessions_page = dev1.get("/account/sessions").await;
    assert_eq!(sessions_page.status, StatusCode::OK);
    let marker = "type=\"hidden\" name=\"session_id\" value=\"";
    let start = sessions_page
        .html
        .find(marker)
        .map(|i| i + marker.len())
        .expect("other session_id");
    let end = sessions_page.html[start..]
        .find('"')
        .map(|i| start + i)
        .expect("closing quote");
    let dev2_sid = sessions_page.html[start..end].to_owned();
    let dev1_sid = all_sessions
        .iter()
        .find(|s| s.id != dev2_sid)
        .expect("dev1")
        .id
        .clone();

    let revoked = dev1
        .post(
            "/account/sessions/revoke",
            &sessions_page.csrf(),
            &[("session_id", dev2_sid.as_str())],
        )
        .await;
    assert!(revoked.status.is_redirection(), "{}", revoked.html);
    assert_eq!(auth.sessions("alice").await.unwrap().len(), 1);

    // 设备 2 携带被吊销前的完整 Cookie（session + SSO）访问 /admin 与全部受保护账户页
    let full_cases = [
        ("/admin", "/account/login?return_to=%2Fadmin"),
        (
            "/account/profile?return_to=%2Fadmin",
            "/account/login?return_to=%2Fadmin",
        ),
        (
            "/account/sessions?return_to=%2Fadmin",
            "/account/login?return_to=%2Fadmin",
        ),
        (
            "/account/tokens?return_to=%2Fadmin",
            "/account/login?return_to=%2Fadmin",
        ),
        (
            "/account/passkeys?return_to=%2Fadmin",
            "/account/login?return_to=%2Fadmin",
        ),
        ("/account/profile", "/account/login"),
        ("/account/sessions", "/account/login"),
        ("/account/tokens", "/account/login"),
        ("/account/passkeys", "/account/login"),
    ];
    for (uri, expected_loc) in full_cases {
        let (status, loc, set_cookies, body) = send_nav(
            &router,
            uri,
            &dev2_jar,
            "text/html,application/xhtml+xml",
            &nav,
        )
        .await;
        assert_eq!(
            status,
            StatusCode::SEE_OTHER,
            "{uri} ({default_policy}): {body}"
        );
        assert_eq!(
            loc.as_deref(),
            Some(expected_loc),
            "{uri} ({default_policy})"
        );
        assert!(
            has_removal_cookie(&set_cookies, SESSION_COOKIE),
            "{uri}: {set_cookies:?}"
        );
        assert!(
            has_removal_cookie(&set_cookies, SSO_COOKIE),
            "{uri}: {set_cookies:?}"
        );
        assert_no_leak(&body, uri, &dev1_sid, &dev2_sid);
    }

    // 仅携带被吊销会话的残留 SSO Cookie 同样必须全部 303 + 清 SSO Cookie + 零泄露
    for (uri, expected_loc) in [
        ("/admin", "/account/login?return_to=%2Fadmin"),
        ("/account/profile", "/account/login"),
        ("/account/sessions", "/account/login"),
        ("/account/tokens", "/account/login"),
        ("/account/passkeys", "/account/login"),
    ] {
        let (status, loc, set_cookies, body) = send_nav(
            &router,
            uri,
            &dev2_sso_only,
            "text/html,application/xhtml+xml",
            &nav,
        )
        .await;
        assert_eq!(
            status,
            StatusCode::SEE_OTHER,
            "sso-only {uri} ({default_policy})"
        );
        assert_eq!(loc.as_deref(), Some(expected_loc));
        assert!(
            has_removal_cookie(&set_cookies, SSO_COOKIE),
            "sso-only {uri}: {set_cookies:?}"
        );
        assert_no_leak(&body, uri, &dev1_sid, &dev2_sid);
    }

    // 边界：有效会话无权访问 /admin/forbidden 仍返回 403 不清 Cookie；AJAX/JSON 返回 401/403；/account/login 不循环
    let (status, loc, set_cookies, _) = send_nav(
        &router,
        "/admin/forbidden",
        &dev1_jar,
        "text/html,application/xhtml+xml",
        &nav,
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert!(loc.is_none());
    assert!(!has_removal_cookie(&set_cookies, SESSION_COOKIE));
    assert!(!has_removal_cookie(&set_cookies, SSO_COOKIE));

    let (json_status, json_loc, _, _) =
        send_nav(&router, "/admin", &dev2_jar, "application/json", &[]).await;
    assert_eq!(json_status, expected_api_status);
    assert!(json_loc.is_none());

    let (xhr_status, xhr_loc, _, _) = send_nav(
        &router,
        "/admin",
        &dev2_jar,
        "text/html",
        &[("x-requested-with", "XMLHttpRequest")],
    )
    .await;
    assert_eq!(xhr_status, expected_api_status);
    assert!(xhr_loc.is_none());

    let (login_status, login_loc, _, _) = send_nav(
        &router,
        "/account/login",
        &dev2_jar,
        "text/html,application/xhtml+xml",
        &nav,
    )
    .await;
    assert_eq!(login_status, StatusCode::OK);
    assert!(login_loc.is_none());

    running.shutdown().await.unwrap();
}

#[tokio::test]
async fn revoked_hub_session_with_sso_cookie_redirects_303_under_required_policy() {
    Box::pin(verify_revoked_device_cannot_leak(
        "required",
        StatusCode::UNAUTHORIZED,
    ))
    .await;
}

#[tokio::test]
async fn revoked_hub_session_with_sso_cookie_redirects_303_under_anonymous_policy() {
    Box::pin(verify_revoked_device_cannot_leak(
        "anonymous",
        StatusCode::FORBIDDEN,
    ))
    .await;
}
