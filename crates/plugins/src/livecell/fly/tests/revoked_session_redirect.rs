//! 被吊销会话携带旧 Cookie 访问受保护页面（HTML GET）的端到端回归测试，
//! 同时覆盖 JSON/AJAX 保持 403、有效会话无权访问保持 403，以及登录设备页时区与悬停偏移提示一致。

use super::support::Fixture;
use crate::auth::{AppCtxAuth, RevokeScope};
use axum::body::Body;
use axum::http::{header, Request, StatusCode};
use tower::ServiceExt;

#[tokio::test]
async fn revoked_session_html_get_clears_cookie_and_redirects_303_to_login() {
    let mut fixture = Fixture::boot().await;
    fixture.browser.login().await;
    let profile = fixture.browser.get("/account/profile").await;
    fixture
        .browser
        .post("/account/tenant", &profile.csrf(), &[("tenant", "alpha")])
        .await;

    let ok = fixture.browser.open("/t/alpha/work?tab=2").await;
    assert_eq!(ok.status, StatusCode::OK, "{}", ok.html);

    let viewer = fixture.viewer().await;
    let subject = viewer.subject().expect("subject").to_owned();
    let session_id = viewer.auth_session().expect("session id").to_owned();
    let stale_cookie = fixture.browser.cookie.clone().expect("session cookie");

    // 吊销当前登录会话（模拟在另一设备点击下线或强制登出）
    let auth = fixture.running.app().auth_sessions().unwrap();
    let revoked = auth
        .revoke(&subject, RevokeScope::Session(session_id))
        .await
        .unwrap();
    assert_eq!(revoked, 1);

    // 1) AJAX / JSON 请求仍保持 403，不跳转 HTML 登录页
    let json_req = Request::builder()
        .method("GET")
        .uri("/t/alpha/work?tab=2")
        .header(header::ACCEPT, "application/json")
        .header(header::COOKIE, &stale_cookie)
        .body(Body::empty())
        .unwrap();
    let json_resp = fixture
        .browser
        .router
        .clone()
        .oneshot(json_req)
        .await
        .unwrap();
    assert_eq!(json_resp.status(), StatusCode::FORBIDDEN);

    // 2) XHR / fetch(cors) 请求同样保持 403
    let xhr_req = Request::builder()
        .method("GET")
        .uri("/t/alpha/work?tab=2")
        .header(header::ACCEPT, "text/html")
        .header("x-requested-with", "XMLHttpRequest")
        .header(header::COOKIE, &stale_cookie)
        .body(Body::empty())
        .unwrap();
    let xhr_resp = fixture
        .browser
        .router
        .clone()
        .oneshot(xhr_req)
        .await
        .unwrap();
    assert_eq!(xhr_resp.status(), StatusCode::FORBIDDEN);

    // 3) 浏览器 HTML GET 导航：必须返回 303 + Location=/account/login?return_to=... + 过期 Set-Cookie
    let nav_req = Request::builder()
        .method("GET")
        .uri("/t/alpha/work?tab=2")
        .header(header::ACCEPT, "text/html,application/xhtml+xml")
        .header("sec-fetch-mode", "navigate")
        .header(header::COOKIE, &stale_cookie)
        .body(Body::empty())
        .unwrap();
    let nav_resp = fixture
        .browser
        .router
        .clone()
        .oneshot(nav_req)
        .await
        .unwrap();
    assert_eq!(nav_resp.status(), StatusCode::SEE_OTHER);
    assert_eq!(
        nav_resp
            .headers()
            .get(header::LOCATION)
            .and_then(|v| v.to_str().ok()),
        Some("/account/login?return_to=%2Ft%2Falpha%2Fwork%3Ftab%3D2")
    );
    let set_cookies: Vec<&str> = nav_resp
        .headers()
        .get_all(header::SET_COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .collect();
    assert!(
        set_cookies
            .iter()
            .any(|c| c.contains("Max-Age=0") || c.contains("1970")),
        "expected expired Set-Cookie to clear revoked session cookie, got: {set_cookies:?}"
    );

    // 4) 即使旧会话 Cookie 在存储中已被彻底删净，再次携带该旧 Cookie 访问仍下发过期 Set-Cookie 并 303 跳登录页
    let repeat_req = Request::builder()
        .method("GET")
        .uri("/t/alpha/work")
        .header(header::ACCEPT, "text/html")
        .header(header::COOKIE, &stale_cookie)
        .body(Body::empty())
        .unwrap();
    let repeat_resp = fixture
        .browser
        .router
        .clone()
        .oneshot(repeat_req)
        .await
        .unwrap();
    assert_eq!(repeat_resp.status(), StatusCode::SEE_OTHER);
    assert_eq!(
        repeat_resp
            .headers()
            .get(header::LOCATION)
            .and_then(|v| v.to_str().ok()),
        Some("/account/login?return_to=%2Ft%2Falpha%2Fwork")
    );
    let repeat_cookies: Vec<&str> = repeat_resp
        .headers()
        .get_all(header::SET_COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .collect();
    assert!(
        repeat_cookies
            .iter()
            .any(|c| c.contains("Max-Age=0") || c.contains("1970")),
        "expected explicit removal Set-Cookie when session is missing from store, got: {repeat_cookies:?}"
    );

    fixture.running.shutdown().await.unwrap();
}

#[tokio::test]
async fn valid_session_without_permission_still_returns_403_without_clearing_cookie() {
    let mut fixture = Fixture::boot().await;
    fixture.browser.login().await;
    let profile = fixture.browser.get("/account/profile").await;
    fixture
        .browser
        .post("/account/tenant", &profile.csrf(), &[("tenant", "alpha")])
        .await;
    let cookie = fixture.browser.cookie.clone().expect("session cookie");

    // 已登录但无权访问 beta 租户：保留真实 403，不重定向也不清 Cookie
    let req = Request::builder()
        .method("GET")
        .uri("/t/beta/work")
        .header(header::ACCEPT, "text/html")
        .header("sec-fetch-mode", "navigate")
        .header(header::COOKIE, &cookie)
        .body(Body::empty())
        .unwrap();
    let resp = fixture.browser.router.clone().oneshot(req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::FORBIDDEN);
    assert!(resp.headers().get(header::LOCATION).is_none());

    fixture.running.shutdown().await.unwrap();
}

#[tokio::test]
async fn unauthenticated_browser_html_get_redirects_without_cookie_while_api_and_passthrough_stay_403(
) {
    let mut fixture = Fixture::boot().await;

    // 1) 无 Cookie 匿名浏览器 HTML GET 导航（如刚退出登录或首次访问）303 跳转登录页并保留 return_to，不下发多余清理 Cookie。
    let nav = Request::builder()
        .method("GET")
        .uri("/t/alpha/work?tab=2")
        .header(header::ACCEPT, "text/html,application/xhtml+xml")
        .header("sec-fetch-mode", "navigate")
        .body(Body::empty())
        .unwrap();
    let nav_resp = fixture.browser.router.clone().oneshot(nav).await.unwrap();
    assert_eq!(nav_resp.status(), StatusCode::SEE_OTHER);
    assert_eq!(
        nav_resp
            .headers()
            .get(header::LOCATION)
            .and_then(|v| v.to_str().ok()),
        Some("/account/login?return_to=%2Ft%2Falpha%2Fwork%3Ftab%3D2")
    );
    assert!(
        nav_resp.headers().get(header::SET_COOKIE).is_none(),
        "anonymous browser redirect without cookie must not emit removal Set-Cookie"
    );

    // 2) 无 Cookie 的 JSON / XHR / Bearer 请求保持 403，不重定向。
    for req in [
        Request::builder()
            .method("GET")
            .uri("/t/alpha/work?tab=2")
            .header(header::ACCEPT, "application/json")
            .body(Body::empty())
            .unwrap(),
        Request::builder()
            .method("GET")
            .uri("/t/alpha/work?tab=2")
            .header(header::ACCEPT, "text/html")
            .header("x-requested-with", "XMLHttpRequest")
            .body(Body::empty())
            .unwrap(),
        Request::builder()
            .method("GET")
            .uri("/t/alpha/work?tab=2")
            .header(header::ACCEPT, "text/html")
            .header(header::AUTHORIZATION, "Basic dXNlcjpwYXNz")
            .body(Body::empty())
            .unwrap(),
    ] {
        let resp = fixture.browser.router.clone().oneshot(req).await.unwrap();
        assert_eq!(resp.status(), StatusCode::FORBIDDEN);
        assert!(resp.headers().get(header::LOCATION).is_none());
    }

    // 3) 显式标记 SiteAuthPolicy::Passthrough 的站点不劫持 403 跳后台登录页。
    let mut passthrough = Request::builder()
        .method("GET")
        .uri("/t/alpha/work")
        .header(header::ACCEPT, "text/html")
        .body(Body::empty())
        .unwrap();
    passthrough.extensions_mut().insert(std::sync::Arc::new(
        kxed_web_site::SitePolicy::new().with_auth(kxed_web_site::SiteAuthPolicy::Passthrough),
    ));
    let passthrough_resp = fixture
        .browser
        .router
        .clone()
        .oneshot(passthrough)
        .await
        .unwrap();
    assert_eq!(passthrough_resp.status(), StatusCode::FORBIDDEN);
    assert!(passthrough_resp.headers().get(header::LOCATION).is_none());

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

    let req = Request::builder()
        .method("GET")
        .uri("/account/sessions")
        .header(header::ACCEPT, "text/html")
        .header(header::COOKIE, &cookie_with_tz)
        .body(Body::empty())
        .unwrap();
    let resp = fixture.browser.router.clone().oneshot(req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let body = axum::body::to_bytes(resp.into_body(), 1024 * 1024)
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
    use axum::routing::get;
    use axum::Router;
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

    // 1) Spoke 携带失效 Cookie 且 Host 合法：同 host 相对路径展开为同源绝对 URL，不裸传相对 next 给 Hub。
    let valid_host_req = Request::builder()
        .method("GET")
        .uri("/operations?tab=1")
        .header(header::HOST, "spoke.example.com")
        .header(header::ACCEPT, "text/html")
        .header("sec-fetch-mode", "navigate")
        .header(header::COOKIE, "kxed_session=stale-session-id")
        .body(Body::empty())
        .unwrap();
    let resp = router.clone().oneshot(valid_host_req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::SEE_OTHER);
    assert_eq!(
        resp.headers()
            .get(header::LOCATION)
            .and_then(|v| v.to_str().ok()),
        Some("https://hub.example.com/account/login?next=https%3A%2F%2Fspoke.example.com%2Foperations%3Ftab%3D1")
    );

    // 2) Spoke 携带失效 Cookie 但 Host 未授权或缺失：拒绝展开到伪造 Host 且不跨站带出相对路径，一律回落 `/`。
    for host in [Some("evil.example.com"), None] {
        let mut builder = Request::builder()
            .method("GET")
            .uri("/operations?tab=1")
            .header(header::ACCEPT, "text/html")
            .header("sec-fetch-mode", "navigate")
            .header(header::COOKIE, "kxed_session=stale-session-id");
        if let Some(h) = host {
            builder = builder.header(header::HOST, h);
        }
        let resp = router
            .clone()
            .oneshot(builder.body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::SEE_OTHER);
        assert_eq!(
            resp.headers()
                .get(header::LOCATION)
                .and_then(|v| v.to_str().ok()),
            Some("https://hub.example.com/account/login?next=%2F"),
            "host={host:?}"
        );
    }

    // 3) 跨站绝对 URL、协议相对 URL 与伪造 return_to 访问 `/account/profile` 均被拦截并回落到同 host `/`。
    for bad in [
        "https%3A%2F%2Fevil.example%2Fphish",
        "%2F%2Fevil.example%2Fphish",
        "https%3A%2F%2Fhub.example.com%2Fadmin",
    ] {
        let req = Request::builder()
            .method("GET")
            .uri(format!("/account/profile?return_to={bad}"))
            .header(header::HOST, "spoke.example.com")
            .header(header::ACCEPT, "text/html")
            .body(Body::empty())
            .unwrap();
        let resp = router.clone().oneshot(req).await.unwrap();
        assert_eq!(resp.status(), StatusCode::SEE_OTHER);
        assert_eq!(
            resp.headers()
                .get(header::LOCATION)
                .and_then(|v| v.to_str().ok()),
            Some("https://hub.example.com/account/login?next=https%3A%2F%2Fspoke.example.com%2F"),
            "bad return_to={bad}"
        );
    }

    running.shutdown().await.unwrap();
}
