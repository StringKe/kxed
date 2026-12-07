use super::browser::Browser;
use super::service::Directory;
use kxed::plugins::auth::{AuthPlugin, MemoryAuthStore};
use kxed::plugins::livecell::{FlyAccountPlugin, FlyAccounts, LivecellPlugin};
use kxed::plugins::session::SessionPlugin;
use kxed::App;
use std::sync::Arc;

/// 提取器拒绝的账户表单仍是带恢复入口的账户失败页，带 no-store 与 same-origin，状态码保留 413、415、422；
/// 恢复入口重新打开提交表单的那一页，登录表单回登录页，其余回账户页。
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn account_forms_rejected_by_the_extractor_still_get_the_protected_failure_page() {
    let accounts =
        Arc::new(FlyAccounts::new("/account", "/work", Arc::new(Directory::default())).unwrap());
    let running = App::new()
        .config(super::fly_config())
        .http_bind("127.0.0.1:0".parse().unwrap())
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
    let form = "application/x-www-form-urlencoded";
    let oversized = format!("csrf={}", "a".repeat(2 * 1024 * 1024));
    for (path, content_type, body, expected, recovery) in [
        (
            "/account/login",
            form,
            "username=alice",
            422,
            "/account/login",
        ),
        (
            "/account/login",
            form,
            "csrf=x&unknown=1",
            422,
            "/account/login",
        ),
        (
            "/account/logout",
            "text/plain",
            "csrf=x",
            415,
            "/account/profile",
        ),
        (
            "/account/password",
            form,
            oversized.as_str(),
            413,
            "/account/profile",
        ),
    ] {
        let (status, headers, page) = browser.send("POST", path, content_type, body).await;
        assert_eq!(status, expected, "{path} {content_type}");
        assert!(
            headers.contains("cache-control: no-store"),
            "{path}: {headers}"
        );
        assert!(
            headers.contains("referrer-policy: same-origin"),
            "{path}: {headers}"
        );
        assert!(
            page.contains(&format!("href=\"{recovery}\"")),
            "{path}: {page}"
        );
    }
    running.shutdown().await.unwrap();
}
