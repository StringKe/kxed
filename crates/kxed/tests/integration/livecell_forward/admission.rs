//! 转发准入闸的公开行为：限流 key 的来源、上传端点是否过闸、拒绝的状态码。
//! 来源是 SecurityPlugin 按 `security.trusted_proxy` 还原的 `ClientIp`；没有 Security 时转发头一概不读。

#![cfg(feature = "livecell")]

use super::plugin;
use super::support::{config_with, event_body, mount_page, request, start_app, upload_request};
use std::net::SocketAddr;

fn budgeted_config(overrides: &[(&str, serde_json::Value)]) -> kxed::config::ConfigLoader {
    let mut all = vec![
        ("livecell.forward.enabled", serde_json::json!(true)),
        (
            "livecell.forward.source_requests_per_second",
            serde_json::json!(1),
        ),
    ];
    all.extend_from_slice(overrides);
    config_with(&all)
}

async fn post_from(addr: SocketAddr, forwarded_for: &str, body: &str) -> u16 {
    request(
        addr,
        &format!(
            "POST /_livecell HTTP/1.1\r\nContent-Type: application/json\r\nX-Forwarded-For: {forwarded_for}\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        ),
    )
    .await
    .status
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn rotating_forwarded_for_cannot_buy_extra_tokens_without_security() {
    let running = start_app(budgeted_config(&[]), plugin()).await;
    let (token, connection, csrf, _) = mount_page(running.http).await;
    let body = event_body(&token, &connection, &csrf, 0);

    // burst = 2 * source_requests_per_second：前两次消耗令牌，第三次必须 429，
    // 伪造的来源 header 不产生新的桶。
    let mut statuses = Vec::new();
    for index in 0..3u8 {
        statuses.push(post_from(running.http, &format!("203.0.113.{index}"), &body).await);
    }
    assert_eq!(statuses[2], 429, "{statuses:?}");
    running.shutdown().await.unwrap();
}

/// 请求自带的 page token 与 Cookie 完全由客户端决定：把它们当限流 key 等于
/// 让攻击者轮换一个 header 就换到另一个桶，source_requests_per_second 形同虚设。
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn rotating_client_supplied_tokens_cannot_buy_extra_tokens() {
    let running = start_app(budgeted_config(&[]), plugin()).await;
    let (token, connection, csrf, _) = mount_page(running.http).await;
    let body = event_body(&token, &connection, &csrf, 0);

    let mut statuses = Vec::new();
    for index in 0..3u8 {
        let response = request(
            running.http,
            &format!(
                "POST /_livecell HTTP/1.1\r\nContent-Type: application/json\r\nx-kxed-page: page-{index}\r\nCookie: kxed_livecell_session=0123456789abcdef0123456789abcde{index}\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{body}",
                body.len()
            ),
        )
        .await;
        statuses.push(response.status);
    }
    assert_eq!(statuses[2], 429, "{statuses:?}");
    running.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_upload_endpoint_is_admitted_through_the_same_gate() {
    let running = start_app(budgeted_config(&[]), plugin()).await;
    let (token, ..) = mount_page(running.http).await;

    let mut statuses = Vec::new();
    for _ in 0..3u8 {
        statuses.push(
            request(running.http, &upload_request(&token, "0123456789"))
                .await
                .status,
        );
    }
    // burst = 2：首屏 GET 与第一次上传各取一个令牌。凭据不匹配的上传本身会被拒，
    // 但之后的上传必须在读 body 之前就以 429 收口。
    assert_ne!(statuses[0], 429, "{statuses:?}");
    assert_eq!(statuses[1..], [429, 429], "{statuses:?}");
    running.shutdown().await.unwrap();
}

#[cfg(feature = "security")]
mod behind_security {
    use super::super::support::{attribute, event_body};
    use super::{budgeted_config, plugin, post_from, request};
    use std::net::SocketAddr;

    /// SecurityPlugin 的 body 上限要装得下 Livecell 的上传上限，否则启动失败。
    async fn start(cidrs: &[&str]) -> kxed::app::Running {
        kxed::App::new()
            .config(budgeted_config(&[
                (
                    "security.trusted_proxy.policy",
                    serde_json::json!("forwarded_headers"),
                ),
                ("security.trusted_proxy.cidrs", serde_json::json!(cidrs)),
                (
                    "security.max_body_bytes",
                    serde_json::json!(64 * 1024 * 1024),
                ),
            ]))
            .http_bind("127.0.0.1:0".parse().unwrap())
            .plugin(kxed::plugins::security::SecurityPlugin::new())
            .plugin(plugin())
            .start()
            .await
            .unwrap()
    }

    /// `forwarded_headers` 下取不到来源的请求在 Security 处得到 503，首屏 GET 也带转发头。
    async fn mount_via(addr: SocketAddr, forwarded_for: &str) -> String {
        let page = request(
            addr,
            &format!("GET /forward HTTP/1.1\r\nX-Forwarded-For: {forwarded_for}\r\nConnection: close\r\n\r\n"),
        )
        .await;
        assert_eq!(page.status, 200, "{}", page.body);
        let token = attribute(&page.body, "data-livecell-page");
        let connection = attribute(&page.body, "data-livecell-connection");
        let csrf = attribute(&page.body, "data-livecell-csrf");
        event_body(token, connection, csrf, 0)
    }

    async fn statuses(addr: SocketAddr, body: &str, chain: impl Fn(u8) -> String) -> Vec<u16> {
        let mut statuses = Vec::new();
        for index in 0..3u8 {
            statuses.push(post_from(addr, &chain(index), body).await);
        }
        statuses
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn each_client_restored_by_security_gets_its_own_bucket() {
        let running = start(&[]).await;
        let body = mount_via(running.http, "198.51.100.1").await;
        let statuses = statuses(running.http, &body, |index| format!("203.0.113.{index}")).await;
        assert!(statuses.iter().all(|status| *status != 429), "{statuses:?}");
        running.shutdown().await.unwrap();
    }

    /// 两跳部署按 `cidrs` 跳过各层代理：同一个客户端左侧伪造的项每次不同，仍落在同一个桶。
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn two_hops_resolve_the_client_and_spoofed_left_entries_share_its_bucket() {
        let running = start(&["127.0.0.0/8", "10.0.0.0/8"]).await;
        let body = mount_via(running.http, "203.0.113.50, 10.1.1.1").await;
        let distinct = statuses(running.http, &body, |index| {
            format!("203.0.113.{index}, 10.1.1.1")
        })
        .await;
        assert!(distinct.iter().all(|status| *status != 429), "{distinct:?}");
        let spoofed = statuses(running.http, &body, |index| {
            format!("6.6.6.{index}, 203.0.113.9, 10.1.1.1")
        })
        .await;
        assert_eq!(spoofed[2], 429, "{spoofed:?}");
        running.shutdown().await.unwrap();
    }

    /// 对端不在 `cidrs` 里时转发头由客户端自己写，Security 取连接对端，轮换转发头换不到新桶。
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_peer_outside_the_cidrs_cannot_spoof_its_source() {
        let running = start(&["10.0.0.0/8"]).await;
        let body = mount_via(running.http, "198.51.100.1").await;
        let statuses = statuses(running.http, &body, |index| format!("203.0.113.{index}")).await;
        assert_eq!(statuses[2], 429, "{statuses:?}");
        running.shutdown().await.unwrap();
    }
}
