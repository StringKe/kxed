//! 转发准入闸的公开行为：限流 key 的来源、上传端点是否过闸、拒绝的状态码。

#![cfg(feature = "livecell")]

use super::plugin;
use super::support::{config_with, event_body, mount_page, request, start_app, upload_request};
use std::net::SocketAddr;

fn budgeted_config(trusted_proxy: &str) -> kxed::RuntimeConfig {
    config_with(&[
        ("livecell.forward.enabled", serde_json::json!(true)),
        ("livecell.forward.source_rps", serde_json::json!(1)),
        (
            "livecell.forward.trusted_proxy",
            serde_json::json!(trusted_proxy),
        ),
    ])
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
async fn rotating_forwarded_for_cannot_buy_extra_tokens_while_the_policy_is_disabled() {
    let running = start_app(budgeted_config("disabled"), plugin()).await;
    let (token, connection, csrf, _) = mount_page(running.http).await;
    let body = event_body(&token, &connection, &csrf, 0);

    // burst = 2 * source_rps：前两次消耗令牌，第三次必须 429，
    // 伪造的来源 header 不产生新的桶。
    let mut statuses = Vec::new();
    for index in 0..3u8 {
        statuses.push(post_from(running.http, &format!("203.0.113.{index}"), &body).await);
    }
    assert_eq!(statuses[2], 429, "{statuses:?}");
    running.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn forwarded_headers_policy_gives_each_declared_client_its_own_bucket() {
    let running = start_app(budgeted_config("forwarded_headers"), plugin()).await;
    let (token, connection, csrf, _) = mount_page(running.http).await;
    let body = event_body(&token, &connection, &csrf, 0);

    let mut statuses = Vec::new();
    for index in 0..3u8 {
        statuses.push(post_from(running.http, &format!("203.0.113.{index}"), &body).await);
    }
    assert!(statuses.iter().all(|status| *status != 429), "{statuses:?}");
    running.shutdown().await.unwrap();
}

/// 请求自带的 page token 与 Cookie 完全由客户端决定：把它们当限流 key 等于
/// 让攻击者轮换一个 header 就换到另一个桶，source_rps 形同虚设。
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn rotating_client_supplied_tokens_cannot_buy_extra_tokens() {
    let running = start_app(budgeted_config("disabled"), plugin()).await;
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
    let running = start_app(budgeted_config("disabled"), plugin()).await;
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
