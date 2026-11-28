//! 通知 relay 的观测：`/api/notice` 发送与管理口 `/metrics` 上的 `kxed_livecell_relay_total`，notify-relay 与 upgrade-mix 的 fly 段共用同一组跨 `LC_VERSION` 拒收判据。

use crate::fly_cluster::browser::Browser;
use crate::fly_cluster::livecell::{self, Socket};
use crate::protocol::{self, http};
use anyhow::{ensure, Context, Result};
use std::time::{Duration, Instant};

pub(crate) const COUNTER_WINDOW: Duration = Duration::from_secs(5);
/// Browser 的读写超时均为 20s；这里把完整 HTTP 调用限制在一个读窗口内。
pub(crate) const SEND_BOUND: Duration = Duration::from_secs(20);

/// 一个 fly-tenant 进程的业务口与管理口。
#[derive(Clone, Copy)]
pub(crate) struct Node {
    pub http: u16,
    pub management: u16,
}

pub(crate) fn send(browser: &mut Browser, message: &str) -> Result<Duration> {
    let body = serde_json::json!({"message":message}).to_string();
    let started = Instant::now();
    let response = browser.request("POST", "/api/notice", "application/json", body.as_bytes())?;
    let elapsed = started.elapsed();
    ensure!(
        response.status == 204,
        "notify returned {}: {}",
        response.status,
        String::from_utf8_lossy(&response.body)
    );
    ensure!(
        elapsed < SEND_BOUND,
        "notify took {elapsed:?}, bound {SEND_BOUND:?}"
    );
    Ok(elapsed)
}

pub(crate) fn metrics(management: u16) -> Result<String> {
    let response = http::request_to(
        "127.0.0.1",
        management,
        "127.0.0.1",
        "GET",
        "/metrics",
        None,
    )?;
    ensure!(response.status == 200);
    Ok(String::from_utf8(response.body)?)
}

/// `target="notify"` 的 relay 计数。
pub(crate) fn relay(management: u16, outcome: &str) -> Result<f64> {
    let series = format!("kxed_livecell_relay_total{{target=\"notify\",outcome=\"{outcome}\"}}");
    value(&metrics(management)?, &series).with_context(|| format!("missing {series}"))
}

/// 全部 target 的 `rejected` 之和：跨版本帧读不出 target，统一记进 topic 桶。
pub(crate) fn rejected_total(management: u16) -> Result<f64> {
    Ok(metrics(management)?
        .lines()
        .filter(|line| {
            line.starts_with("kxed_livecell_relay_total{") && line.contains("outcome=\"rejected\"")
        })
        .filter_map(|line| line.rsplit_once(' ')?.1.parse::<f64>().ok())
        .sum())
}

pub(crate) fn live_nodes(management: u16) -> Result<f64> {
    value(&metrics(management)?, "kxed_fabric_live_nodes").context("missing kxed_fabric_live_nodes")
}

pub(crate) fn value(text: &str, name: &str) -> Option<f64> {
    text.lines()
        .find_map(|line| line.strip_prefix(name)?.strip_prefix(' ')?.parse().ok())
}

/// `recipient` 上 alice 的 page 收不到 `sender` 所在进程发出的跨版本 relay 帧：接收侧 `rejected` 增加、`delivered` 不变，发送调用有界返回且发送侧 `sent` 增加，随后接收侧本机通知照常送达且从没出现过跨版本的通知。
pub(crate) fn cross_version_drop(
    recipient: Node,
    sender: Node,
    password: &str,
    marker: &str,
) -> Result<Duration> {
    let mut owner = Browser::new(recipient.http);
    owner.sign_in("alice", password, None, "acme")?;
    let (page, _) = livecell::mount(&mut owner, "/t/acme/orders")?;
    let (mut socket, _) = Socket::open(&owner, &page)?;
    let control = format!("{marker}-local-control");
    send(&mut owner, &control)?;
    socket.await_push(&control)?;
    let rejected = rejected_total(recipient.management)?;
    let delivered = relay(recipient.management, "delivered")?;
    let sent = relay(sender.management, "sent")?;
    let mut remote = owner.clone();
    remote.port = sender.http;
    let dropped = format!("{marker}-must-drop");
    let elapsed = send(&mut remote, &dropped)?;
    ensure!(
        relay(sender.management, "sent")? > sent,
        "the cross-version relay was not admitted on the sender"
    );
    let counted = protocol::retry(
        "receiver rejects the cross-version relay observably",
        COUNTER_WINDOW,
        || {
            let after = rejected_total(recipient.management)?;
            ensure!(
                after > rejected,
                "a node dropped a relay frame of another LC_VERSION silently: rejected={after}, before={rejected}"
            );
            Ok(())
        },
    );
    // 在计数观察结束后用本机通知证明 page 仍在接收，同时检查此前所有推送。
    let barrier = format!("{marker}-local-barrier");
    send(&mut owner, &barrier)?;
    socket.await_push_without(&barrier, Some(&dropped))?;
    ensure!(
        relay(recipient.management, "delivered")? == delivered,
        "the receiver delivered a relay frame of another LC_VERSION"
    );
    counted?;
    Ok(elapsed)
}

#[cfg(test)]
mod tests {
    use super::value;

    #[test]
    fn a_series_is_read_by_its_exact_name_and_labels() {
        let text = "kxed_livecell_relay_total{target=\"notify\",outcome=\"sent\"} 7\nkxed_livecell_relay_total{target=\"notify\",outcome=\"sent2\"} 9\nkxed_fabric_live_nodes 3\n";
        let sent = "kxed_livecell_relay_total{target=\"notify\",outcome=\"sent\"}";
        assert_eq!(value(text, sent), Some(7.0));
        assert_eq!(value(text, "kxed_fabric_live_nodes"), Some(3.0));
        assert_eq!(value(text, "kxed_fabric_live"), None);
    }
}
