use super::browser::Browser;
use super::service::Directory;
use kxed::plugins::auth::{AuthPlugin, MemoryAuthStore};
use kxed::plugins::livecell::{FlyAccountPlugin, FlyAccounts, LivecellPlugin};
use kxed::plugins::session::SessionPlugin;
use kxed::{App, RuntimeConfig};
use std::sync::Arc;

/// 提取器拒绝的账户表单仍是带恢复入口的账户失败页，带 no-store 与 no-referrer，状态码保留 413、415、422。
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn account_forms_rejected_by_the_extractor_still_get_the_protected_failure_page() {
    let accounts =
        Arc::new(FlyAccounts::new("/account", "/work", Arc::new(Directory::default())).unwrap());
    let running = App::new()
        .runtime_config(RuntimeConfig::ephemeral().unwrap())
        .http_bind("127.0.0.1:0".parse().unwrap())
        .plugin(SessionPlugin::new())
        .plugin(
            AuthPlugin::new()
                .with_store(Arc::new(MemoryAuthStore::new(16).unwrap()))
                .with_sessions()
                .with_validator(accounts.clone()),
        )
        .plugin(FlyAccountPlugin::new(accounts))
        .plugin(LivecellPlugin::new())
        .start()
        .await
        .unwrap();
    let mut browser = Browser::new(running.http);
    let form = "application/x-www-form-urlencoded";
    let oversized = format!("csrf={}", "a".repeat(2 * 1024 * 1024));
    for (path, content_type, body, expected) in [
        ("/account/login", form, "username=alice", 422),
        ("/account/login", form, "csrf=x&unknown=1", 422),
        ("/account/logout", "text/plain", "csrf=x", 415),
        ("/account/password", form, oversized.as_str(), 413),
    ] {
        let (status, headers, page) = browser.send("POST", path, content_type, body).await;
        assert_eq!(status, expected, "{path} {content_type}");
        assert!(
            headers.contains("cache-control: no-store"),
            "{path}: {headers}"
        );
        assert!(
            headers.contains("referrer-policy: no-referrer"),
            "{path}: {headers}"
        );
        assert!(page.contains("href=\"/account/login\""), "{path}: {page}");
    }
    running.shutdown().await.unwrap();
}
