//! 登录来源与 handler 的 `ClientIp` 同一个地址：没有 Security 时是连接对端，Security 按 `security.trusted_proxy` 还原。

use super::service::Directory;
use super::support::Reply;
use crate::auth::{AuthPlugin, AuthSessions, MemoryAuthStore};
use crate::livecell::{FlyAccountPlugin, FlyAccounts, LivecellPlugin};
use crate::session::SessionPlugin;
use kxed_core::http::extract::ConnectInfo;
use kxed_core::http::middleware::map_request;
use kxed_core::http::{Body, Request, Router, StatusCode, header, to_bytes};
use kxed_core::testing::{PluginHarness, RunningPluginHarness};
use std::net::{IpAddr, SocketAddr};
use std::sync::Arc;

const PEER: &str = "10.0.0.7:5000";
const FORWARDED: &str = "203.0.113.9, 198.51.100.4";
const AGENT: &str = "KxedTest/1.0 (fly)";
#[cfg(any(
    feature = "livecell-security",
    all(feature = "livecell", feature = "security")
))]
const SINGLE_HOP: &[&str] = &[];
#[cfg(any(
    feature = "livecell-security",
    all(feature = "livecell", feature = "security")
))]
const PROXY_NETWORKS: &[&str] = &["10.0.0.0/8"];

/// `security` 为 `None` 时不注册 SecurityPlugin；否则是它的 `trusted_proxy.policy` 与 `cidrs`。
async fn boot(
    security: Option<(&str, &[&str])>,
) -> Result<(RunningPluginHarness, Arc<Directory>), String> {
    let directory = Arc::new(Directory::default());
    let accounts =
        Arc::new(FlyAccounts::new("/account", "/t/{tenant}/work", directory.clone()).unwrap());
    let mut harness = PluginHarness::new()
        .config_override("audit.actor_id_type", "varchar")
        .config_override("auth.anonymous_paths", ["/account/login"]);
    if let Some((policy, cidrs)) = security {
        harness = with_security(harness, policy, cidrs);
    }
    let running = harness
        .plugin(SessionPlugin::new())
        .plugin(
            AuthPlugin::new()
                .with_store(MemoryAuthStore::new(64).unwrap(), accounts.clone())
                .with_sessions(),
        )
        .plugin(FlyAccountPlugin::new(accounts))
        .plugin(LivecellPlugin::new())
        .boot_http(Router::new(), None)
        .await
        .map_err(|error| error.to_string())?;
    Ok((running, directory))
}

#[cfg(any(
    feature = "livecell-security",
    all(feature = "livecell", feature = "security")
))]
fn with_security(harness: PluginHarness, policy: &str, cidrs: &[&str]) -> PluginHarness {
    harness
        .config_override("security.trusted_proxy.policy", policy)
        .config_override("security.trusted_proxy.cidrs", cidrs)
        .config_override("security.max_body_bytes", 4 * 1024 * 1024)
        .plugin(crate::security::SecurityPlugin::new())
}

#[cfg(not(any(
    feature = "livecell-security",
    all(feature = "livecell", feature = "security")
)))]
fn with_security(_harness: PluginHarness, _policy: &str, _cidrs: &[&str]) -> PluginHarness {
    panic!("SecurityPlugin needs the security feature")
}

/// 从 `peer` 带一组转发头提交一次登录，返回 service 收到的来源。
async fn login_source(
    running: &RunningPluginHarness,
    directory: &Directory,
    peer: &str,
    forwarded: &[(&str, &str)],
) -> Option<IpAddr> {
    let peer: SocketAddr = peer.parse().unwrap();
    // SecurityPlugin 的限流对每个请求都要来源：取登录页的 GET 与登录 POST 带同一组对端地址与转发头。
    let router = running
        .http()
        .unwrap()
        .layer(map_request(move |mut req: Request| async move {
            req.extensions_mut().insert(ConnectInfo(peer));
            req
        }));
    let mut page = Request::builder().uri("/account/login");
    for (name, value) in forwarded {
        page = page.header(*name, *value);
    }
    let page = router.call_oneshot(page.body(Body::empty()).unwrap()).await;
    assert_eq!(page.status(), StatusCode::OK);
    let cookie = page.headers()[header::SET_COOKIE]
        .to_str()
        .unwrap()
        .split(';')
        .next()
        .unwrap()
        .to_owned();
    let html = to_bytes(page.into_body(), 1024 * 1024).await.unwrap();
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
        .header(header::USER_AGENT, AGENT)
        .header(header::COOKIE, cookie);
    for (name, value) in forwarded {
        request = request.header(*name, *value);
    }
    let request = request.body(Body::from(body)).unwrap();
    let response = router.call_oneshot(request).await;
    assert!(response.status().is_redirection(), "{}", response.status());
    directory.last_source()
}

fn ip(value: &str) -> Option<IpAddr> {
    Some(value.parse().unwrap())
}

#[tokio::test]
async fn without_security_the_connection_peer_is_the_source_and_forwarded_headers_are_ignored() {
    let (mut running, directory) = boot(None).await.unwrap();
    let forwarded = [("x-forwarded-for", FORWARDED)];
    assert_eq!(
        login_source(&running, &directory, PEER, &forwarded).await,
        ip("10.0.0.7")
    );
    running.shutdown().await.unwrap();
}

#[cfg(any(
    feature = "livecell-security",
    all(feature = "livecell", feature = "security")
))]
#[tokio::test]
async fn a_single_trusted_proxy_hands_over_the_rightmost_forwarded_address() {
    let (mut running, directory) = boot(Some(("forwarded_headers", SINGLE_HOP))).await.unwrap();
    let forwarded = [("x-forwarded-for", FORWARDED)];
    assert_eq!(
        login_source(&running, &directory, PEER, &forwarded).await,
        ip("198.51.100.4")
    );
    let real_ip = [("x-real-ip", "198.51.100.5")];
    assert_eq!(
        login_source(&running, &directory, PEER, &real_ip).await,
        ip("198.51.100.5")
    );
    running.shutdown().await.unwrap();
    let (mut running, directory) = boot(Some(("peer", SINGLE_HOP))).await.unwrap();
    assert_eq!(
        login_source(&running, &directory, PEER, &forwarded).await,
        ip("10.0.0.7")
    );
    running.shutdown().await.unwrap();
}

/// 两跳部署按 `cidrs` 跳过各层代理；能直连 listener 的客户端自写转发头时，来源仍是它自己的对端地址。
#[cfg(any(
    feature = "livecell-security",
    all(feature = "livecell", feature = "security")
))]
#[tokio::test]
async fn multi_hop_proxies_resolve_the_client_and_a_direct_peer_cannot_spoof_its_source() {
    let (mut running, directory) = boot(Some(("forwarded_headers", PROXY_NETWORKS)))
        .await
        .unwrap();
    let two_hops = [("x-forwarded-for", "6.6.6.6, 203.0.113.9, 10.1.1.1")];
    assert_eq!(
        login_source(&running, &directory, PEER, &two_hops).await,
        ip("203.0.113.9")
    );
    let spoofed = [("x-forwarded-for", "198.51.100.77")];
    assert_eq!(
        login_source(&running, &directory, "192.0.2.5:4000", &spoofed).await,
        ip("192.0.2.5")
    );
    running.shutdown().await.unwrap();
}

#[cfg(any(
    feature = "livecell-security",
    all(feature = "livecell", feature = "security")
))]
async fn boot_warnings(security: Option<(&str, &[&str])>) -> usize {
    let (warnings, guard) = crate::livecell::warn_count::WarnCount::install();
    let (mut running, _) = boot(security).await.unwrap();
    running.shutdown().await.unwrap();
    drop(guard);
    warnings.count()
}

/// 同机反向代理之后，未声明的来源会让全站共用一个登录失败计数；启动期要说出来，声明了 Security 策略则不再提示。
#[cfg(any(
    feature = "livecell-security",
    all(feature = "livecell", feature = "security")
))]
#[tokio::test]
async fn an_undeclared_proxy_policy_warns_at_start_and_a_declared_one_does_not() {
    // SecurityPlugin 有每进程只写一次的 warn，先启动一轮让它落在比较之外。
    boot_warnings(Some(("peer", SINGLE_HOP))).await;
    let declared = boot_warnings(Some(("peer", SINGLE_HOP))).await;
    assert_eq!(
        boot_warnings(Some(("unset", SINGLE_HOP))).await,
        declared + 1
    );
    assert_eq!(
        boot_warnings(Some(("forwarded_headers", SINGLE_HOP))).await,
        declared
    );
    assert!(boot_warnings(None).await >= 1);
}

/// 登录写进认证记录的来源与 service 收到的是同一个地址，`User-Agent` 取请求头。
#[tokio::test]
async fn a_web_login_records_the_source_address_and_user_agent_on_the_session() {
    let (mut running, directory) = boot(None).await.unwrap();
    let forwarded = [("x-forwarded-for", FORWARDED)];
    let source = login_source(&running, &directory, PEER, &forwarded).await;
    let sessions = running.require_state::<AuthSessions>().unwrap();
    let listed = sessions.sessions("alice").await.unwrap();
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].ip, source);
    assert_eq!(listed[0].user_agent.as_deref(), Some(AGENT));
    running.shutdown().await.unwrap();
}
