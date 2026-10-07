//! 登录来源：默认跟随 Security 的代理策略，未装载时取连接对端；声明可信代理才读转发头，取不到时退回对端。

use super::service::Directory;
use super::support::Reply;
use crate::{FlyAccountPlugin, FlyAccounts, LivecellPlugin};
use axum::{
    body::Body,
    extract::ConnectInfo,
    http::{header, Request, StatusCode},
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
    boot_with(trusted_proxy, None, false).await
}

async fn boot_with(
    trusted_proxy: Option<&str>,
    security_policy: Option<&str>,
    register_security: bool,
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
    #[cfg(feature = "security")]
    if register_security {
        harness = harness.plugin(kxed_plugin_security::SecurityPlugin::new());
    }
    #[cfg(not(feature = "security"))]
    assert!(
        !register_security,
        "SecurityPlugin needs the security feature"
    );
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
    let peer: SocketAddr = PEER.parse().unwrap();
    // SecurityPlugin 的限流对每个请求都要来源：取登录页的 GET 与登录 POST 带同一组对端地址与转发头。
    let router = running
        .http()
        .unwrap()
        .layer(axum::Extension(ConnectInfo(peer)));
    let mut page = Request::builder().uri("/account/login");
    for (name, value) in forwarded {
        page = page.header(*name, *value);
    }
    let page = router
        .clone()
        .oneshot(page.body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(page.status(), StatusCode::OK);
    let cookie = page.headers()[header::SET_COOKIE]
        .to_str()
        .unwrap()
        .split(';')
        .next()
        .unwrap()
        .to_owned();
    let html = axum::body::to_bytes(page.into_body(), 1024 * 1024)
        .await
        .unwrap();
    let csrf = Reply {
        status: StatusCode::OK,
        html: String::from_utf8(html.to_vec()).unwrap(),
        location: None,
        retry_after: None,
    }
    .csrf();
    let body = format!(
        "csrf={}&username=alice&password=correct-password",
        percent_encoding::utf8_percent_encode(&csrf, percent_encoding::NON_ALPHANUMERIC)
    );
    let mut request = Request::builder()
        .method("POST")
        .uri("/account/login")
        .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
        .header("sec-fetch-site", "same-origin")
        .header(header::COOKIE, cookie);
    for (name, value) in forwarded {
        request = request.header(*name, *value);
    }
    let request = request.body(Body::from(body)).unwrap();
    let response = router.oneshot(request).await.unwrap();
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
async fn a_security_section_without_the_security_plugin_leaves_the_peer() {
    let (mut running, directory) = boot_with(None, Some("forwarded_headers"), false)
        .await
        .unwrap();
    assert_eq!(
        login_source(&running, &directory).await,
        Some("10.0.0.7".parse().unwrap())
    );
    running.shutdown().await.unwrap();
}

async fn boot_warnings(
    trusted_proxy: Option<&str>,
    security_policy: Option<&str>,
    register_security: bool,
) -> usize {
    let (warnings, guard) = crate::warn_count::WarnCount::install();
    let (mut running, _) = boot_with(trusted_proxy, security_policy, register_security)
        .await
        .unwrap();
    running.shutdown().await.unwrap();
    drop(guard);
    warnings.count()
}

/// 同机反向代理之后，未声明的来源会让全站共用一个登录失败计数；启动期要说出来，显式选择则不再提示。
#[tokio::test]
async fn an_undeclared_peer_source_warns_at_start_and_an_explicit_choice_does_not() {
    let peer = boot_warnings(Some("peer"), None, false).await;
    assert_eq!(boot_warnings(None, None, false).await, peer + 1);
    assert_eq!(boot_warnings(Some("inherit"), None, false).await, peer + 1);
    assert_eq!(
        boot_warnings(Some("forwarded_headers"), None, false).await,
        peer
    );
}

#[cfg(feature = "security")]
#[tokio::test]
async fn a_declared_security_policy_silences_the_login_source_warning() {
    // SecurityPlugin 有每进程只写一次的 warn，先启动一轮让它落在比较之外。
    boot_warnings(Some("peer"), Some("peer"), true).await;
    for policy in ["peer", "forwarded_headers"] {
        let explicit = boot_warnings(Some(policy), Some(policy), true).await;
        assert_eq!(
            boot_warnings(None, Some(policy), true).await,
            explicit,
            "{policy}"
        );
    }
}

#[cfg(feature = "security")]
#[tokio::test]
async fn the_default_inherits_the_security_policy_and_peer_overrides_it() {
    let (mut running, directory) = boot_with(None, Some("forwarded_headers"), true)
        .await
        .unwrap();
    assert_eq!(
        login_source(&running, &directory).await,
        Some("198.51.100.4".parse().unwrap()),
        "inherit follows security.trusted_proxy.policy"
    );
    running.shutdown().await.unwrap();
    let (mut running, directory) = boot_with(Some("peer"), Some("forwarded_headers"), true)
        .await
        .unwrap();
    assert_eq!(
        login_source(&running, &directory).await,
        Some("10.0.0.7".parse().unwrap())
    );
    running.shutdown().await.unwrap();
    let (mut running, directory) = boot_with(Some("inherit"), Some("peer"), true)
        .await
        .unwrap();
    assert_eq!(
        login_source(&running, &directory).await,
        Some("10.0.0.7".parse().unwrap())
    );
    running.shutdown().await.unwrap();
}
