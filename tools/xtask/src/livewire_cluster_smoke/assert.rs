use super::spawn::{self, ClusterNodes, PORT_HTTP_A, PORT_HTTP_B};
use crate::protocol::http;
use anyhow::{bail, ensure, Context, Result};
use std::path::Path;
use std::time::{Duration, Instant};

struct MountedPage {
    token: String,
    connection: String,
    csrf: String,
}

pub fn run_assertions(nodes: &mut ClusterNodes, shared_dir: &Path) -> Result<()> {
    let page_a = wait_for_mount(PORT_HTTP_A, "Node A")?;
    let page_b = wait_for_mount(PORT_HTTP_B, "Node B")?;
    wait_for_convergence(&[PORT_HTTP_A, PORT_HTTP_B], 2)?;

    assert_forwarded_event(PORT_HTTP_B, &page_a)?;
    assert_forwarded_upload(PORT_HTTP_B, &page_a, shared_dir, 1)?;
    assert_forward_metrics(PORT_HTTP_B)?;

    spawn::send_sigkill(&nodes.process_a)?;
    let _ = nodes.process_a.wait();

    assert_remount_after_kill(PORT_HTTP_B, &page_a)?;
    assert_fresh_mount_after_kill(PORT_HTTP_B, &page_a.token, &page_b.token)?;

    spawn::stop_cleanly(&mut nodes.process_b, Duration::from_secs(10))?;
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
                let token = extract_attr(html, "data-livewire-page")?;
                ensure!(
                    token.len() == 48,
                    "{name} token must be 48 hex characters in clustered mode"
                );
                ensure!(
                    html.contains("data-livewire-store") || html.contains("data-livewire-restore"),
                    "{name} HTML must contain Livewire store/restore markers"
                );
                let connection = extract_attr(html, "data-livewire-connection")?;
                let csrf = extract_attr(html, "data-livewire-csrf")?;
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
            "/_livewire",
            Some(body.as_bytes()),
        )?;
        if resp.status == 200 {
            let body_str = std::str::from_utf8(&resp.body)?;
            if body_str.contains("\"kind\":\"remount\"") {
                std::thread::sleep(Duration::from_millis(100));
                continue;
            }
            ensure!(
                body_str.contains("noop") || body_str.contains("morph") || body_str.contains("ok"),
                "unexpected event response: {body_str}"
            );
            return Ok(());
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
            "/_livewire/upload",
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
        let prefix = format!("kxed_livewire_forward_total{{op=\"{op}\",outcome=\"ok\"}}");
        let val = metric_value(body, &prefix).context(format!("missing metric {prefix}"))?;
        ensure!(val >= 1.0, "metric {prefix} expected >= 1, got {val}");
    }
    Ok(())
}

fn assert_remount_after_kill(port: u16, page: &MountedPage) -> Result<()> {
    let body = format!(
        r#"{{"version":1,"connection":"{}","page":"{}","csrf":"{}","revision":0,"event_id":"r1","kind":"event","target":"noop","payload":{{}},"updates":[],"calls":[{{"method":"noop","params":[],"metadata":{{}}}}]}}"#,
        page.connection, page.token, page.csrf
    );
    let deadline = Instant::now() + Duration::from_secs(15);
    while Instant::now() < deadline {
        let resp = http::request_to(
            "127.0.0.1",
            port,
            "127.0.0.1",
            "POST",
            "/_livewire",
            Some(body.as_bytes()),
        )?;
        if resp.status == 200 {
            let body_str = std::str::from_utf8(&resp.body)?;
            ensure!(
                body_str.contains("\"kind\":\"remount\""),
                "expected remount signal, got {body_str}"
            );
            return Ok(());
        }
        ensure!(
            resp.status == 503,
            "old token request returned unexpected status {}",
            resp.status
        );
        std::thread::sleep(Duration::from_millis(100));
    }
    bail!("node B did not emit remount signal for killed node A within 15s")
}

fn assert_fresh_mount_after_kill(port: u16, old_token: &str, node_b_token: &str) -> Result<()> {
    let resp = http::request_to("127.0.0.1", port, "127.0.0.1", "GET", "/", None)?;
    ensure!(resp.status == 200, "fresh mount returned {}", resp.status);
    let html = std::str::from_utf8(&resp.body)?;
    let new_token = extract_attr(html, "data-livewire-page")?;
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
