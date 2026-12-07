use super::browser::{csrf, Browser};
use super::service::Directory;
use kxed::plugins::auth::{AuthPlugin, MemoryAuthStore};
use kxed::plugins::livecell::{FlyAccountPlugin, FlyAccounts, LivecellPlugin};
use kxed::plugins::security::SecurityPlugin;
use kxed::plugins::session::SessionPlugin;
use kxed::App;
use std::sync::Arc;

/// 局域网明文 HTTP（无 `Sec-Fetch-Site`）：登录页返回 `Referrer-Policy: same-origin`；同源 `Origin` 与 `Host` 匹配通过外层 CSRF 并登录成功，
/// `Origin: null` 与跨站 `Origin` 仍被外层 `SecurityPlugin` 严格拦截返回 403。
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn lan_plain_http_login_passes_security_csrf_with_same_origin_and_blocks_null_or_cross_site()
{
    let accounts =
        Arc::new(FlyAccounts::new("/account", "/work", Arc::new(Directory::default())).unwrap());
    let running = App::new()
        .config(super::fly_config())
        .http_bind("127.0.0.1:0".parse().unwrap())
        .plugin(SecurityPlugin::new())
        .plugin(SessionPlugin::new())
        .plugin(
            AuthPlugin::new()
                .with_store(MemoryAuthStore::new(16).unwrap(), accounts.clone())
                .with_sessions(),
        )
        .plugin(FlyAccountPlugin::new(accounts))
        .plugin(LivecellPlugin::new())
        .start()
        .await
        .unwrap();

    let mut browser = Browser::new(running.http);
    let lan_host = "192.168.22.206:18000";
    let form = "application/x-www-form-urlencoded";

    let (status, headers, page) = browser
        .send_with_headers("GET", "/account/login", lan_host, &[], form, "")
        .await;
    assert_eq!(status, 200);
    assert!(
        headers.contains("referrer-policy: same-origin"),
        "expected same-origin referrer policy on login page: {headers}"
    );
    let body = format!("csrf={}&username=alice&password=test-password", csrf(&page));

    // 模拟 Chrome 收到 no-referrer 后发送的 Origin: null -> 必须 403
    let (null_status, _, _) = browser
        .send_with_headers(
            "POST",
            "/account/login",
            lan_host,
            &[("Origin", "null")],
            form,
            &body,
        )
        .await;
    assert_eq!(null_status, 403);

    // 跨站 Origin -> 必须 403
    let (cross_status, _, _) = browser
        .send_with_headers(
            "POST",
            "/account/login",
            lan_host,
            &[("Origin", "http://evil.example:18000")],
            form,
            &body,
        )
        .await;
    assert_eq!(cross_status, 403);

    // 同源局域网 HTTP（无 Sec-Fetch-Site，Origin 与 Host 匹配）-> 通过外层 CSRF 并登录成功 303
    let (ok_status, ok_headers, _) = browser
        .send_with_headers(
            "POST",
            "/account/login",
            lan_host,
            &[("Origin", "http://192.168.22.206:18000")],
            form,
            &body,
        )
        .await;
    assert_eq!(ok_status, 303, "headers: {ok_headers}");
    assert!(ok_headers.contains("location: /work"), "{ok_headers}");

    running.shutdown().await.unwrap();
}
