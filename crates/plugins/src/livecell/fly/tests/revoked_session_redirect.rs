//! 被吊销会话携带旧 Cookie 访问受保护页面（HTML GET）的端到端回归测试，
//! 同时覆盖 JSON/AJAX 保持 403、有效会话无权访问保持 403，以及登录设备页时区与悬停偏移提示一致。

use super::support::Fixture;
use crate::auth::{AppCtxAuth, RevokeScope};
use kxed_core::http::Router;
use kxed_core::http::body::Body;
use kxed_core::http::response::Response;
use kxed_core::http::{Request, StatusCode, header, request::Builder};

async fn signed_in_to_alpha() -> Fixture {
    let mut fixture = Fixture::boot().await;
    fixture.browser.login().await;
    let profile = fixture.browser.get("/account/profile").await;
    fixture
        .browser
        .post("/account/tenant", &profile.csrf(), &[("tenant", "alpha")])
        .await;
    fixture
}

async fn send_get(router: &Router, request: Builder) -> Response {
    router
        .clone()
        .call_oneshot(request.body(Body::empty()).unwrap())
        .await
}

fn navigation(path: &str) -> Builder {
    Request::get(path)
        .header(header::ACCEPT, "text/html,application/xhtml+xml")
        .header("sec-fetch-mode", "navigate")
}

fn api_requests(path: &str) -> [Builder; 2] {
    [
        Request::get(path).header(header::ACCEPT, "application/json"),
        Request::get(path)
            .header(header::ACCEPT, "text/html")
            .header("x-requested-with", "XMLHttpRequest"),
    ]
}

fn assert_redirect(response: &Response, target: &str) {
    assert_eq!(response.status(), StatusCode::SEE_OTHER);
    assert_eq!(response.headers()[header::LOCATION], target);
}

fn assert_forbidden(response: &Response) {
    assert_eq!(response.status(), StatusCode::FORBIDDEN);
    assert!(response.headers().get(header::LOCATION).is_none());
}

fn clears_cookie(response: &Response) -> bool {
    response
        .headers()
        .get_all(header::SET_COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .any(|value| {
            value
                .split(';')
                .skip(1)
                .any(|part| part.contains("Max-Age=0") || part.contains("1970"))
        })
}

#[tokio::test]
async fn revoked_session_html_get_clears_cookie_and_redirects_303_to_login() {
    let mut fixture = signed_in_to_alpha().await;
    let path = "/t/alpha/work?tab=2";
    let ok = fixture.browser.open(path).await;
    assert_eq!(ok.status, StatusCode::OK, "{}", ok.html);
    let viewer = fixture.viewer().await;
    let subject = viewer.subject().expect("subject");
    let session_id = viewer.auth_session().expect("session id").to_owned();
    let stale_cookie = fixture.browser.cookie.as_deref().expect("session cookie");
    let auth = fixture.running.app().auth_sessions().unwrap();
    let revoked = auth
        .revoke(subject, RevokeScope::Session(session_id))
        .await
        .unwrap();
    assert_eq!(revoked, 1);

    let router = &fixture.browser.router;
    for request in api_requests(path) {
        let response = send_get(router, request.header(header::COOKIE, stale_cookie)).await;
        assert_forbidden(&response);
    }
    for (request, target) in [
        (
            navigation(path),
            "/account/login?return_to=%2Ft%2Falpha%2Fwork%3Ftab%3D2",
        ),
        (
            Request::get("/t/alpha/work").header(header::ACCEPT, "text/html"),
            "/account/login?return_to=%2Ft%2Falpha%2Fwork",
        ),
    ] {
        let response = send_get(router, request.header(header::COOKIE, stale_cookie)).await;
        assert_redirect(&response, target);
        assert!(
            clears_cookie(&response),
            "expected an expired Set-Cookie on redirect to {target}"
        );
    }
    fixture.running.shutdown().await.unwrap();
}

#[tokio::test]
async fn valid_session_without_permission_still_returns_403_without_clearing_cookie() {
    let mut fixture = signed_in_to_alpha().await;
    let cookie = fixture.browser.cookie.as_deref().expect("session cookie");
    let request = Request::get("/t/beta/work")
        .header(header::ACCEPT, "text/html")
        .header("sec-fetch-mode", "navigate")
        .header(header::COOKIE, cookie);
    let response = send_get(&fixture.browser.router, request).await;
    assert_forbidden(&response);
    assert!(!clears_cookie(&response));
    fixture.running.shutdown().await.unwrap();
}

#[tokio::test]
async fn unauthenticated_browser_html_get_redirects_without_cookie_while_api_and_passthrough_stay_403()
 {
    let mut fixture = Fixture::boot().await;
    let router = &fixture.browser.router;
    let path = "/t/alpha/work?tab=2";
    let response = send_get(router, navigation(path)).await;
    assert_redirect(
        &response,
        "/account/login?return_to=%2Ft%2Falpha%2Fwork%3Ftab%3D2",
    );
    assert!(response.headers().get(header::SET_COOKIE).is_none());

    let basic = Request::get(path)
        .header(header::ACCEPT, "text/html")
        .header(header::AUTHORIZATION, "Basic dXNlcjpwYXNz");
    for request in api_requests(path).into_iter().chain([basic]) {
        assert_forbidden(&send_get(router, request).await);
    }
    let passthrough = Request::get("/t/alpha/work")
        .header(header::ACCEPT, "text/html")
        .extension(std::sync::Arc::new(
            kxed_web_site::SitePolicy::new().with_auth(kxed_web_site::SiteAuthPolicy::Passthrough),
        ));
    assert_forbidden(&send_get(router, passthrough).await);
    fixture.running.shutdown().await.unwrap();
}

#[tokio::test]
async fn sessions_page_renders_all_timestamps_in_requested_timezone_with_offset_tooltip() {
    let mut fixture = Fixture::new_localized().await;
    fixture.browser.login().await;
    let cookie = fixture.browser.cookie.clone().expect("session cookie");
    let cookie_with_tz = format!(
        "{cookie}; {}=Asia%2FDubai",
        kxed_livecell::fly::panel::TIMEZONE_COOKIE
    );

    let req = Request::get("/account/sessions")
        .header(header::ACCEPT, "text/html")
        .header(header::COOKIE, &cookie_with_tz);
    let resp = send_get(&fixture.browser.router, req).await;
    assert_eq!(resp.status(), StatusCode::OK);
    let body = kxed_core::http::body::to_bytes(resp.into_body(), 1024 * 1024)
        .await
        .unwrap();
    let html = String::from_utf8(body.to_vec()).unwrap();

    // 当前会话行的 登录时间、最近活跃、到期时间 3 个 <time> 均统一带 Asia/Dubai 与 UTC+04:00 悬停提示，
    // 且 datetime 严格等于持久化 UTC unix seconds，正文与 title 均为 UTC+04:00 墙钟时间。
    let auth = fixture.running.app().auth_sessions().unwrap();
    let viewer = fixture.viewer().await;
    let subject = viewer.subject().expect("logged-in subject");
    let listed = auth.sessions(subject).await.unwrap();
    assert_eq!(listed.len(), 1);
    let info = &listed[0];
    assert!(info.expires_at > info.created_at);
    assert!(info.last_seen_at >= info.created_at);

    let utc = kxed_livecell::fly::ViewerTimezone::utc();
    let dubai = kxed_livecell::fly::ViewerTimezone::new("Asia/Dubai").unwrap();
    for ts in [info.created_at, info.last_seen_at, info.expires_at] {
        let expected_iso = utc.format_strftime(ts, "%Y-%m-%dT%H:%M:%SZ").unwrap();
        let expected_wall = dubai.format_datetime(ts);
        let expected_title = dubai
            .format_strftime(ts, "%Y-%m-%d %H:%M:%S UTC%:z")
            .unwrap();
        assert!(
            html.contains(&format!(r#"datetime="{expected_iso}""#)),
            "missing exact UTC datetime {expected_iso}: {html}"
        );
        assert!(
            html.contains(&format!(r#"title="{expected_title}""#)),
            "missing UTC+04:00 title {expected_title}: {html}"
        );
        assert!(
            html.contains(&format!("><!--kx:t-->{expected_wall}<!--/kx:t--></time>")),
            "missing Asia/Dubai wall text {expected_wall}: {html}"
        );
    }
    assert_eq!(
        html.matches(r#"data-livecell-tz="Asia/Dubai""#).count(),
        3,
        "{html}"
    );
    assert_eq!(
        html.matches("UTC+04:00\"").count(),
        3,
        "all 3 session timestamps (created_at, last_seen_at, expires_at) must show UTC+04:00 in title: {html}"
    );

    fixture.running.shutdown().await.unwrap();
}

#[tokio::test]
async fn sign_in_again_restricts_next_to_same_host_relative_path_and_falls_back_to_root() {
    use super::service::Directory;
    use crate::auth::{AuthPlugin, MemoryAuthStore};
    use crate::livecell::{FlyAccountPlugin, FlyAccounts, FlySsoConfig, LivecellPlugin};
    use crate::session::SessionPlugin;
    use kxed_core::http::router::get;
    use kxed_core::testing::PluginHarness;
    use serde_json::json;
    use std::sync::Arc;

    let accounts =
        Arc::new(FlyAccounts::new("/account", "/", Arc::new(Directory::default())).unwrap());
    let sso = FlySsoConfig::enabled()
        .with_login_url("https://hub.example.com/account/login")
        .with_allowed_redirect_hosts(["spoke.example.com", "hub.example.com"]);
    let mut running = PluginHarness::new()
        .config_override("audit.actor_id_type", json!("varchar"))
        .config_override("auth.default_policy", json!("anonymous"))
        .config_override("session.cookie.secure", json!(false))
        .plugin(SessionPlugin::new())
        .plugin(
            AuthPlugin::new()
                .with_store(MemoryAuthStore::new(32).unwrap(), accounts.clone())
                .with_sessions(),
        )
        .plugin(FlyAccountPlugin::new(accounts).with_sso(sso))
        .plugin(LivecellPlugin::new())
        .boot_http(
            Router::new().route("/operations", get(|| async { StatusCode::FORBIDDEN })),
            None,
        )
        .await
        .unwrap();
    let router = running.http().unwrap();

    for (host, expected) in [
        (
            Some("spoke.example.com"),
            "https://hub.example.com/account/login?next=https%3A%2F%2Fspoke.example.com%2Foperations%3Ftab%3D1",
        ),
        (
            Some("evil.example.com"),
            "https://hub.example.com/account/login?next=%2F",
        ),
        (None, "https://hub.example.com/account/login?next=%2F"),
    ] {
        let mut request = Request::get("/operations?tab=1")
            .header(header::ACCEPT, "text/html")
            .header("sec-fetch-mode", "navigate")
            .header(header::COOKIE, "kxed_session=stale-session-id");
        if let Some(host) = host {
            request = request.header(header::HOST, host);
        }
        assert_redirect(&send_get(&router, request).await, expected);
    }
    for bad in [
        "https%3A%2F%2Fevil.example%2Fphish",
        "%2F%2Fevil.example%2Fphish",
        "https%3A%2F%2Fhub.example.com%2Fadmin",
    ] {
        let request = Request::get(format!("/account/profile?return_to={bad}"))
            .header(header::HOST, "spoke.example.com")
            .header(header::ACCEPT, "text/html");
        assert_redirect(
            &send_get(&router, request).await,
            "https://hub.example.com/account/login?next=https%3A%2F%2Fspoke.example.com%2F",
        );
    }
    running.shutdown().await.unwrap();
}
