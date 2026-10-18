use super::remount;
use super::reply::{self, EventReply};
use super::spawn::{http_a, http_b, ClusterNodes, BROADCAST_TOKEN};
use super::ws;
use crate::protocol::http;
use crate::support::process;
use anyhow::{bail, ensure, Context, Result};
use std::path::Path;
use std::time::{Duration, Instant};

pub(super) struct MountedPage {
    pub token: String,
    pub connection: String,
    pub csrf: String,
}

pub fn run_assertions(nodes: &mut ClusterNodes, shared_dir: &Path) -> Result<()> {
    let page_a = wait_for_mount(http_a(), "Node A")?;
    let page_b = wait_for_mount(http_b(), "Node B")?;
    wait_for_convergence(&[http_a(), http_b()], 2)?;

    assert_forwarded_event(http_b(), &page_a)?;
    assert_forwarded_upload(http_b(), &page_a, shared_dir, 1)?;
    assert_forward_metrics(http_b())?;
    let mut socket_b = assert_cluster_push_fanout(&page_b)?;
    super::publish::assert_cluster_publish(&mut socket_b)?;
    super::publish::assert_cluster_notify_route()?;
    drop(socket_b);

    process::send_sigkill(&nodes.process_a)?;
    let _ = nodes.process_a.wait();

    remount::assert_remount_signal_after_kill(http_b(), &page_a)?;
    let remounted = remount::assert_remount_restores_form_state(http_b(), &page_a)?;
    remount::assert_remount_replay_is_idempotent(http_b(), &page_a, &remounted)?;
    assert_fresh_mount_after_kill(http_b(), &page_a.token, &page_b.token)?;

    // 关停预算是进程级 shutdown_timeout（12s），begin_drain 只从中切一段而不追加
    // 窗口；断言窗口必须大于它，否则慢机器上会把合同内的关停判成失败。
    process::stop_cleanly(&mut nodes.process_b, Duration::from_secs(20))?;
    Ok(())
}

fn wait_for_convergence(ports: &[u16], expected_nodes: usize) -> Result<()> {
    let deadline = Instant::now() + Duration::from_secs(15);
    for &port in ports {
        let mut ready = false;
        while Instant::now() < deadline {
            if let Ok(resp) =
                http::request_to("127.0.0.1", port, "127.0.0.1", "GET", "/metrics", None)
            {
                if resp.status == 200 {
                    let body = std::str::from_utf8(&resp.body)?;
                    if let Some(val) = metric_value(body, "kxed_fabric_live_nodes") {
                        if val as usize == expected_nodes {
                            ready = true;
                            break;
                        }
                    }
                }
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        ensure!(
            ready,
            "port {port} did not observe {expected_nodes} live nodes within 15s"
        );
    }
    Ok(())
}

fn wait_for_mount(port: u16, name: &str) -> Result<MountedPage> {
    let deadline = Instant::now() + Duration::from_secs(30);
    while Instant::now() < deadline {
        if let Ok(resp) = http::request_to("127.0.0.1", port, "127.0.0.1", "GET", "/", None) {
            if resp.status == 200 {
                let html = std::str::from_utf8(&resp.body)?;
                let token = extract_attr(html, "data-livecell-page")?;
                ensure!(
                    token.len() == 48,
                    "{name} token must be 48 hex characters in clustered mode"
                );
                ensure!(
                    html.contains("data-livecell-store") || html.contains("data-livecell-restore"),
                    "{name} HTML must contain Livecell store/restore markers"
                );
                let connection = extract_attr(html, "data-livecell-connection")?;
                let csrf = extract_attr(html, "data-livecell-csrf")?;
                return Ok(MountedPage {
                    token,
                    connection,
                    csrf,
                });
            }
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    bail!("{name} did not become ready within 30s")
}

fn assert_forwarded_event(port: u16, page: &MountedPage) -> Result<()> {
    let body = format!(
        r#"{{"version":1,"connection":"{}","page":"{}","csrf":"{}","revision":0,"event_id":"e1","kind":"event","target":"noop","payload":{{}},"updates":[],"calls":[{{"method":"noop","params":[],"metadata":{{}}}}]}}"#,
        page.connection, page.token, page.csrf
    );
    let deadline = Instant::now() + Duration::from_secs(15);
    while Instant::now() < deadline {
        let resp = http::request_to(
            "127.0.0.1",
            port,
            "127.0.0.1",
            "POST",
            "/_livecell",
            Some(body.as_bytes()),
        )?;
        if resp.status == 200 {
            let body_str = std::str::from_utf8(&resp.body)?;
            match reply::event_reply(body_str, "e1", 0)? {
                EventReply::Applied => return Ok(()),
                EventReply::Remount => {
                    std::thread::sleep(Duration::from_millis(100));
                    continue;
                }
            }
        }
        ensure!(
            resp.status == 503,
            "forwarding event returned unexpected status {}",
            resp.status
        );
        std::thread::sleep(Duration::from_millis(100));
    }
    bail!("forwarded event did not succeed within 15s")
}

fn assert_forwarded_upload(
    port: u16,
    page: &MountedPage,
    shared_dir: &Path,
    revision: u64,
) -> Result<()> {
    let payload = b"smoke-cluster-upload-payload";
    let rev_str = revision.to_string();
    let headers = [
        ("content-type", "application/octet-stream"),
        ("x-kxed-page", page.token.as_str()),
        ("x-kxed-connection", page.connection.as_str()),
        ("x-kxed-csrf", page.csrf.as_str()),
        ("x-kxed-revision", rev_str.as_str()),
        ("x-kxed-upload-field", "field%3Aavatar"),
        ("x-kxed-upload-name", "avatar.png"),
        ("x-kxed-upload-type", "image%2Fpng"),
    ];
    let deadline = Instant::now() + Duration::from_secs(15);
    while Instant::now() < deadline {
        let resp = http::request_with_headers_to(
            "127.0.0.1",
            port,
            "127.0.0.1",
            "POST",
            "/_livecell/upload",
            &headers,
            Some(payload),
        )?;
        if resp.status == 200 {
            let body_str = std::str::from_utf8(&resp.body)?;
            ensure!(
                body_str.contains("avatar.png"),
                "upload response omitted filename: {body_str}"
            );
            let expected_file = shared_dir.join(format!("{}-avatar.png", page.token));
            ensure!(
                expected_file.is_file(),
                "shared file was not created at {}",
                expected_file.display()
            );
            let saved = std::fs::read(&expected_file)?;
            ensure!(saved == payload, "uploaded file contents mismatch");
            return Ok(());
        }
        ensure!(
            resp.status == 503,
            "forwarding upload returned unexpected status {}",
            resp.status
        );
        std::thread::sleep(Duration::from_millis(100));
    }
    bail!("forwarded upload did not succeed within 15s")
}

fn assert_forward_metrics(port: u16) -> Result<()> {
    let resp = http::request_to("127.0.0.1", port, "127.0.0.1", "GET", "/metrics", None)?;
    ensure!(resp.status == 200, "metrics returned {}", resp.status);
    let body = std::str::from_utf8(&resp.body)?;
    for op in ["message", "upload_auth", "upload_commit"] {
        let prefix = format!("kxed_livecell_forward_total{{operation=\"{op}\",outcome=\"ok\"}}");
        let val = metric_value(body, &prefix).context(format!("missing metric {prefix}"))?;
        ensure!(val >= 1.0, "metric {prefix} expected >= 1, got {val}");
    }
    Ok(())
}

/// 证明 push 是真实跨进程扇出，而不是同进程投递或指标计数的间接证据：Node B 的
/// page 在 mount 时订阅了 `cluster:broadcast`，Node A 上触发的 push 必须经 Fabric
/// relay 到达 Node B 并投递到一条落在 Node B 上的真实 WebSocket 连接。
fn assert_cluster_push_fanout(page_b: &MountedPage) -> Result<ws::WsClient> {
    let mut socket = ws::WsClient::connect(http_b(), "/_livecell")
        .context("connecting cluster smoke WebSocket to node B")?;
    let connect_message = format!(
        r#"{{"version":1,"connection":"{}","page":"{}","csrf":"{}","revision":0,"event_id":"connect","kind":"connect","target":"connect"}}"#,
        page_b.connection, page_b.token, page_b.csrf
    );
    socket.send_text(&connect_message)?;
    let ack = socket
        .recv_text()
        .context("reading connect ack from node B")?;
    ensure!(
        !ack.contains("\"error\":{"),
        "node B rejected WebSocket connect: {ack}"
    );

    assert_broadcast_trigger_is_guarded()?;
    let authorization = format!("Bearer {BROADCAST_TOKEN}");
    let resp = http::request_with_headers_to(
        "127.0.0.1",
        http_a(),
        "127.0.0.1",
        "POST",
        "/cluster-broadcast",
        &[("authorization", authorization.as_str())],
        None,
    )?;
    ensure!(
        resp.status == 200,
        "cluster-broadcast trigger on node A returned {}",
        resp.status
    );

    let pushed = socket
        .recv_text()
        .context("node B did not receive the cross-process push within its read timeout")?;
    ensure!(
        pushed.contains("\"name\":\"cluster:broadcast\""),
        "node B WebSocket frame did not carry the pushed effect: {pushed}"
    );
    ensure!(
        pushed.contains("cluster-fanout-smoke"),
        "node B WebSocket frame did not carry the push marker: {pushed}"
    );
    Ok(socket)
}

/// 扇出触发会让全集群 relay，匿名请求与跨站 GET 都不能触发它。
fn assert_broadcast_trigger_is_guarded() -> Result<()> {
    let anonymous = http::request_to(
        "127.0.0.1",
        http_a(),
        "127.0.0.1",
        "POST",
        "/cluster-broadcast",
        None,
    )?;
    ensure!(
        anonymous.status == 401,
        "anonymous cluster-broadcast returned {}",
        anonymous.status
    );
    let wrong = [("authorization", "Bearer wrong-token")];
    let forged = http::request_with_headers_to(
        "127.0.0.1",
        http_a(),
        "127.0.0.1",
        "POST",
        "/cluster-broadcast",
        &wrong,
        None,
    )?;
    ensure!(
        forged.status == 401,
        "cluster-broadcast with a wrong token returned {}",
        forged.status
    );
    let cross_site = http::request_to(
        "127.0.0.1",
        http_a(),
        "127.0.0.1",
        "GET",
        "/cluster-broadcast",
        None,
    )?;
    ensure!(
        cross_site.status == 405,
        "GET cluster-broadcast returned {}",
        cross_site.status
    );
    Ok(())
}

fn assert_fresh_mount_after_kill(port: u16, old_token: &str, node_b_token: &str) -> Result<()> {
    let resp = http::request_to("127.0.0.1", port, "127.0.0.1", "GET", "/", None)?;
    ensure!(resp.status == 200, "fresh mount returned {}", resp.status);
    let html = std::str::from_utf8(&resp.body)?;
    let new_token = extract_attr(html, "data-livecell-page")?;
    ensure!(new_token.len() == 48, "new token must be 48 hex characters");
    ensure!(
        new_token != old_token,
        "fresh mount returned stale token from killed node"
    );
    ensure!(
        new_token[..16] == node_b_token[..16],
        "fresh mount token must be tagged with Node B"
    );
    Ok(())
}

fn extract_attr(html: &str, name: &str) -> Result<String> {
    let marker = format!("{name}=\"");
    let after = html
        .split_once(&marker)
        .with_context(|| format!("missing attribute {name}"))?
        .1;
    let val = after
        .split_once('"')
        .with_context(|| format!("unterminated attribute {name}"))?
        .0;
    Ok(val.to_string())
}

fn metric_value(metrics: &str, line_prefix: &str) -> Option<f64> {
    for line in metrics.lines() {
        if line.starts_with(line_prefix) {
            if let Some(val_str) = line.rsplit(' ').next() {
                if let Ok(val) = val_str.parse::<f64>() {
                    return Some(val);
                }
            }
        }
    }
    None
}
