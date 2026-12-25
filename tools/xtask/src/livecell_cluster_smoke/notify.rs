//! 按收件人的会话通知：登录用户 alice 的页面与 WebSocket 都在 Node A，handler 在 Node B 执行，通知经 relay 写进 Node A 上的页面；Node A 被 SIGSTOP 或 SIGKILL 时 Node B 上的调用照常返回，恢复或重启后的新通知照常送达。

use super::assert::{extract_attr, metric_value, wait_for_convergence};
use super::spawn::{ClusterNodes, GATE, http_a, http_b};
use super::ws::WsClient;
use crate::protocol::{self, http};
use crate::support;
use anyhow::{Context, Result, bail, ensure};
use serde_json::json;
use std::process::Command;
use std::time::{Duration, Instant};

const GUARD: &str = "user";
/// JWT 的 `sub` 要能转换成 `audit.actor_id_type`，缺省是十进制主键。
const USER: &str = "42";
/// 与 `examples/livecell-cluster/src/access.rs` 的 `ISSUER` 一致。
const ISSUER: &str = "kxed-livecell-cluster";
/// 一条带标记的通知前面可能排着别的推送帧（停顿期间那条 relay 在恢复后照常送达）。
const MAX_SKIPPED_FRAMES: usize = 16;

pub(super) struct SignedIn {
    socket: WsClient,
}

impl SignedIn {
    /// alice 带 JWT 在 Node A 打开首页并连上 WebSocket，page 与连接都由 Node A 持有。
    pub(super) fn open(nodes: &ClusterNodes) -> Result<Self> {
        let token = nodes.signer.issued_by(ISSUER, USER)?;
        let bearer = format!("Bearer {token}");
        let html = protocol::retry("signed-in mount on node A", Duration::from_secs(30), || {
            let response = http::request_with_headers_to(
                "127.0.0.1",
                http_a(),
                "127.0.0.1",
                "GET",
                "/",
                &[("authorization", bearer.as_str())],
                None,
            )?;
            ensure!(
                response.status == 200,
                "signed-in GET / on node A returned {} {:?}: {}",
                response.status,
                response.headers.get("www-authenticate"),
                String::from_utf8_lossy(&response.body)
            );
            Ok(String::from_utf8(response.body)?)
        })?;
        let mut connect = json!({
            "version": 1, "connection": extract_attr(&html, "data-livecell-connection")?,
            "page": extract_attr(&html, "data-livecell-page")?, "csrf": extract_attr(&html, "data-livecell-csrf")?,
            "revision": 0, "event_id": "connect", "kind": "connect", "target": "connect",
        });
        let guard = extract_attr(&html, "data-livecell-guard").ok();
        ensure!(
            guard.as_deref() == Some(GUARD),
            "the signed-in page on node A is not bound to guard {GUARD}: {guard:?}"
        );
        connect["guard"] = json!(GUARD);
        let mut socket = WsClient::connect_as(http_a(), "/_livecell", &token)
            .context("connecting alice's WebSocket to node A")?;
        socket.send_text(&connect.to_string())?;
        let ack = socket.recv_text().context("reading alice's connect ack")?;
        ensure!(
            !ack.contains("\"error\":{"),
            "node A rejected alice's WebSocket connect: {ack}"
        );
        Ok(Self { socket })
    }

    /// 读到写着 `text` 的通知 morph 为止，每次读受 WebSocket 读超时约束。
    pub(super) fn await_notification(&mut self, text: &str) -> Result<()> {
        for _ in 0..MAX_SKIPPED_FRAMES {
            let frame = self
                .socket
                .recv_text()
                .with_context(|| format!("alice's page on node A never received {text}"))?;
            if frame.contains("livecell-notifications") && frame.contains(text) {
                return Ok(());
            }
        }
        bail!("alice's page on node A received {MAX_SKIPPED_FRAMES} frames without {text}")
    }
}

/// Node B 没有 alice 的会话，写入数 0、relay `sent` 涨 1，通知经 relay 写进 Node A 的页面；Node A 本机发写入数 1。
pub(super) fn assert_recipient_notify(page: &mut SignedIn) -> Result<()> {
    let sent = relay(http_b(), "sent")?;
    let delivered = relay(http_a(), "delivered")?;
    expect_written(notify(http_b(), GUARD, "cluster-notify-relayed")?, 0)?;
    page.await_notification("cluster-notify-relayed")?;
    ensure!(
        relay(http_b(), "sent")? == sent + 1.0,
        "node B did not count one notify relay as sent"
    );
    protocol::retry("node A delivered metric", Duration::from_secs(5), || {
        ensure!(relay(http_a(), "delivered")? > delivered);
        Ok(())
    })?;
    expect_written(notify(http_a(), GUARD, "cluster-notify-local")?, 1)?;
    page.await_notification("cluster-notify-local")?;
    let invalid = notify(http_b(), "User", "cluster-notify-invalid")?;
    ensure!(
        invalid.0 == 400,
        "cluster-notify with an invalid guard returned {}",
        invalid.0
    );
    println!(
        "notify relay: node B -> alice's page on node A delivered, node A local write 1, invalid guard 400"
    );
    Ok(())
}

/// SIGSTOP 只持续一次调用：Node A 还在成员里，tell 进入连接缓冲，计一次 `sent`；SIGCONT 后先等收敛再发新通知。
pub(super) fn assert_notify_while_stopped(nodes: &ClusterNodes, page: &mut SignedIn) -> Result<()> {
    let before = attempts(http_b())?;
    signal(nodes, "-STOP")?;
    let started = Instant::now();
    let outcome = notify(http_b(), GUARD, "cluster-notify-stopped");
    let elapsed = started.elapsed();
    signal(nodes, "-CONT")?;
    expect_written(outcome?, 0)?;
    let after = attempts(http_b())?;
    ensure!(
        after == before + 1.0,
        "notify while node A was stopped changed the relay count by {}",
        after - before
    );
    wait_for_convergence(&[http_a(), http_b()], 2)?;
    expect_written(notify(http_b(), GUARD, "cluster-notify-resumed")?, 0)?;
    page.await_notification("cluster-notify-resumed")?;
    println!(
        "notify relay: SIGSTOP node A, call on node B returned in {}ms, relay attempts +1; after SIGCONT the next notification reached node A",
        elapsed.as_millis()
    );
    Ok(())
}

/// Node A 已被 SIGKILL：紧接着发的一条按当时的成员表 tell 或不 tell，都照常返回；Node B 判 A 离开后停止 tell，计数不变。
pub(super) fn assert_notify_after_kill() -> Result<()> {
    let before = attempts(http_b())?;
    let started = Instant::now();
    expect_written(notify(http_b(), GUARD, "cluster-notify-killed")?, 0)?;
    let elapsed = started.elapsed();
    let killed = attempts(http_b())? - before;
    wait_for_convergence(&[http_b()], 1)?;
    let alone = attempts(http_b())?;
    expect_written(notify(http_b(), GUARD, "cluster-notify-alone")?, 0)?;
    ensure!(
        attempts(http_b())? == alone,
        "node B still told a peer after node A left the membership"
    );
    println!(
        "notify relay: SIGKILL node A, call on node B returned in {}ms with relay attempts +{killed}; alone it sends none",
        elapsed.as_millis()
    );
    Ok(())
}

/// Node A 以同一配置重启后，alice 重新打开页面，Node B 发的新通知照常送达。
pub(super) fn assert_notify_after_restart(nodes: &mut ClusterNodes) -> Result<()> {
    nodes.relaunch_a()?;
    wait_for_convergence(&[http_a(), http_b()], 2)?;
    let mut page = SignedIn::open(nodes)?;
    expect_written(notify(http_b(), GUARD, "cluster-notify-restarted")?, 0)?;
    page.await_notification("cluster-notify-restarted")?;
    println!("notify relay: node A restarted, the next notification reached its new page");
    Ok(())
}

fn notify(port: u16, guard: &str, text: &str) -> Result<(u16, String)> {
    let response = http::request_with_headers_to(
        "127.0.0.1",
        port,
        "127.0.0.1",
        "POST",
        &format!("/cluster-notify/{guard}/{USER}"),
        &GATE,
        Some(text.as_bytes()),
    )?;
    Ok((
        response.status,
        String::from_utf8_lossy(&response.body).into_owned(),
    ))
}

fn expect_written((status, body): (u16, String), written: usize) -> Result<()> {
    ensure!(
        status == 200 && body.contains(&format!("notified {written} local sessions")),
        "cluster-notify returned {status}: {body}"
    );
    Ok(())
}

fn relay(port: u16, outcome: &str) -> Result<f64> {
    let response = http::request_to("127.0.0.1", port, "127.0.0.1", "GET", "/metrics", None)?;
    ensure!(
        response.status == 200,
        "metrics returned {}",
        response.status
    );
    let series = format!("kxed_livecell_relay_total{{target=\"notify\",outcome=\"{outcome}\"}}");
    Ok(metric_value(std::str::from_utf8(&response.body)?, &series).unwrap_or(0.0))
}

/// tell 被接下（`sent`）与被拒（`rejected`）都是一次 relay 尝试。
fn attempts(port: u16) -> Result<f64> {
    Ok(relay(port, "sent")? + relay(port, "rejected")?)
}

fn signal(nodes: &ClusterNodes, name: &str) -> Result<()> {
    let pid = nodes.process_a.id().to_string();
    support::run(Command::new("kill").args([name, pid.as_str()]))
}
