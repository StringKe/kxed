//! 登录来源：默认跟随 Security 的代理策略，未装载时取连接对端；声明可信代理才读转发头，取不到时退回对端。

use super::service::Directory;
use super::support::Browser;
use crate::{FlyAccountPlugin, FlyAccounts, LivecellPlugin};
use axum::{
    body::Body,
    extract::ConnectInfo,
    http::{header, Request},
    Router,
};
use kxed_core::testing::{PluginHarness, RunningPluginHarness};
use kxed_plugin_auth::{AuthPlugin, MemoryAuthStore};
use kxed_plugin_session::SessionPlugin;
use std::net::{IpAddr, SocketAddr};
use std::sync::Arc;
use tower::ServiceExt;

const PEER: &str = "10.0.0.7:5000";
const FORWARDED: &str = "203.0.113.9, 198.51.100.4";

async fn boot(
    trusted_proxy: Option<&str>,
) -> Result<(RunningPluginHarness, Arc<Directory>), String> {
    boot_with(trusted_proxy, None).await
}

async fn boot_with(
    trusted_proxy: Option<&str>,
    security_policy: Option<&str>,
) -> Result<(RunningPluginHarness, Arc<Directory>), String> {
    let directory = Arc::new(Directory::default());
    let accounts =
        Arc::new(FlyAccounts::new("/account", "/t/{tenant}/work", directory.clone()).unwrap());
    let mut harness = PluginHarness::new()
        .config_override("audit.actor_id_type", "varchar")
        .config_override("auth.anonymous_paths", ["/account/login"]);
    if let Some(mode) = trusted_proxy {
        harness = harness.config_override("fly.accounts.trusted_proxy", mode);
    }
    if let Some(policy) = security_policy {
        harness = harness
            .config_override("security.trusted_proxy.policy", policy)
            .config_override("security.body_limit_bytes", 4 * 1024 * 1024);
    }
    let running = harness
        .plugin(SessionPlugin::new())
        .plugin(
            AuthPlugin::new()
                .with_store(
                    Arc::new(MemoryAuthStore::new(64).unwrap()),
                    accounts.clone(),
                )
                .with_sessions(),
        )
        .plugin(FlyAccountPlugin::new(accounts))
        .plugin(LivecellPlugin::new())
        .boot_http(Router::new(), None)
        .await
        .map_err(|error| error.to_string())?;
    Ok((running, directory))
}

/// 带对端地址与 X-Forwarded-For 提交一次登录，返回 service 收到的来源。
async fn login_source(running: &RunningPluginHarness, directory: &Directory) -> Option<IpAddr> {
    login_source_with(running, directory, &[("x-forwarded-for", FORWARDED)]).await
}

async fn login_source_with(
    running: &RunningPluginHarness,
    directory: &Directory,
    forwarded: &[(&str, &str)],
) -> Option<IpAddr> {
    let mut browser = Browser {
        router: running.http().unwrap(),
        cookie: None,
    };
    let csrf = browser.get("/account/login").await.csrf();
    let body = format!(
        "csrf={}&username=alice&password=correct-password",
        percent_encoding::utf8_percent_encode(&csrf, percent_encoding::NON_ALPHANUMERIC)
    );
    let mut request = Request::builder()
        .method("POST")
        .uri("/account/login")
        .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
        .header(header::COOKIE, browser.cookie.clone().unwrap());
    for (name, value) in forwarded {
        request = request.header(*name, *value);
    }
    let mut request = request.body(Body::from(body)).unwrap();
    let peer: SocketAddr = PEER.parse().unwrap();
    request.extensions_mut().insert(ConnectInfo(peer));
    let response = browser.router.clone().oneshot(request).await.unwrap();
    assert!(response.status().is_redirection(), "{}", response.status());
    directory.last_source()
}

#[tokio::test]
async fn the_connection_peer_is_the_source_and_forwarded_headers_are_ignored_by_default() {
    let (mut running, directory) = boot(None).await.unwrap();
    assert_eq!(
        login_source(&running, &directory).await,
        Some("10.0.0.7".parse().unwrap())
    );
    running.shutdown().await.unwrap();
}

#[tokio::test]
async fn a_trusted_proxy_hands_over_the_rightmost_forwarded_address() {
    let (mut running, directory) = boot(Some("forwarded_headers")).await.unwrap();
    assert_eq!(
        login_source(&running, &directory).await,
        Some("198.51.100.4".parse().unwrap())
    );
    running.shutdown().await.unwrap();
}

#[tokio::test]
async fn a_trusted_proxy_reads_real_ip_and_falls_back_to_the_peer_over_budget() {
    let (mut running, directory) = boot(Some("forwarded_headers")).await.unwrap();
    let real_ip = [("x-real-ip", "198.51.100.5")];
    assert_eq!(
        login_source_with(&running, &directory, &real_ip).await,
        Some("198.51.100.5".parse().unwrap())
    );
    let padding = format!(
        "{FORWARDED},{}",
        " ".repeat(kxed_core::MAX_FORWARDED_HEADER_BYTES)
    );
    let oversized = [("x-forwarded-for", padding.as_str())];
    assert_eq!(
        login_source_with(&running, &directory, &oversized).await,
        Some("10.0.0.7".parse().unwrap())
    );
    running.shutdown().await.unwrap();
}

#[tokio::test]
async fn an_unknown_trusted_proxy_mode_fails_the_boot() {
    assert!(boot(Some("first_hop")).await.is_err());
    assert!(boot(Some("disabled")).await.is_err());
}

#[tokio::test]
async fn the_default_inherits_the_security_policy_and_peer_overrides_it() {
    let (mut running, directory) = boot_with(None, Some("forwarded_headers")).await.unwrap();
    assert_eq!(
        login_source(&running, &directory).await,
        Some("198.51.100.4".parse().unwrap()),
        "inherit follows security.trusted_proxy.policy"
    );
    running.shutdown().await.unwrap();
    let (mut running, directory) = boot_with(Some("peer"), Some("forwarded_headers"))
        .await
        .unwrap();
    assert_eq!(
        login_source(&running, &directory).await,
        Some("10.0.0.7".parse().unwrap())
    );
    running.shutdown().await.unwrap();
    let (mut running, directory) = boot_with(Some("inherit"), Some("peer")).await.unwrap();
    assert_eq!(
        login_source(&running, &directory).await,
        Some("10.0.0.7".parse().unwrap())
    );
    running.shutdown().await.unwrap();
}
