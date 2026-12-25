mod container;

use crate::protocol::http;
use crate::protocol::ws_client::WsClient;
use crate::support::jwt::Signer;
use anyhow::{Context, Result, ensure};
use container::Placement;
use std::time::{Duration, Instant};

const IO: Duration = Duration::from_secs(3);
const READ_IDLE: Duration = Duration::from_secs(5);
const WRITE_READ_IDLE: Duration = Duration::from_secs(120);
// 写期限 60s，加读空闲场景相同的 10s 观测余量，仍早于读空闲与出站 stall 的 120s。
const WRITE_WINDOW: Duration = Duration::from_secs(70);
const READ_WINDOW: Duration = Duration::from_secs(15);
const STARTUP: Duration = Duration::from_secs(90);
const POLL: Duration = Duration::from_millis(100);
const READ_COUNTER: &str =
    "kxed_connection_read_timeout_total{protocol=\"websocket\",reason=\"read_idle\"}";
const WRITE_COUNTER: &str =
    "kxed_connection_write_timeout_total{protocol=\"websocket\",phase=\"write\"}";
const CONNECTIONS: &str = "kxed_connection_in_flight";

pub fn run() -> Result<()> {
    let placement = Placement::create()?;
    placement.build()?;
    let (signer, secret) = Signer::random()?;
    for writing in [false, true] {
        placement.launch(if writing { WRITE_READ_IDLE } else { READ_IDLE }, &secret)?;
        let result = scenario(&placement, &signer, writing);
        if result.is_err() {
            placement.logs();
        }
        let removed = placement.remove_app();
        result?;
        removed?;
    }
    println!(
        "PASS ws-blackhole: idle and blocked-write connections reclaimed; fresh connections usable"
    );
    Ok(())
}

fn scenario(placement: &Placement, signer: &Signer, writing: bool) -> Result<()> {
    wait(STARTUP, || {
        let response = http::request_to(
            "127.0.0.1",
            placement.management,
            "127.0.0.1",
            "GET",
            "/readyz",
            None,
        )?;
        ensure!(
            response.status == 200,
            "application not ready: {}",
            response.status
        );
        Ok(())
    })?;
    let idle_before = metric(placement, READ_COUNTER)?;
    let write_before = metric(placement, WRITE_COUNTER)?;
    let connections = metric(placement, CONNECTIONS)?;
    let mut socket = open(placement, signer)?;
    ensure!(
        metric(placement, CONNECTIONS)? == connections + 1.0,
        "upgrade did not consume one connection slot"
    );
    socket.send_text(r#"{"text":"before-blackhole"}"#)?;
    ensure!(
        String::from_utf8_lossy(socket.recv()?.bytes()).contains("before-blackhole"),
        "WebSocket control round-trip failed"
    );
    placement.filter(true)?;
    let started = Instant::now();
    socket.send_text(r#"{"text":"must-not-reach-server"}"#)?;
    let window = if writing { WRITE_WINDOW } else { READ_WINDOW };
    let body = serde_json::to_vec(&serde_json::json!({"text": "x".repeat(60_000)}))?;
    let authorization = format!("Bearer {}", signer.operator()?);
    let mut accepted = 0;
    let mut busy = 0;
    loop {
        if writing {
            let response = http::request_with_headers_to(
                "127.0.0.1",
                placement.http,
                "127.0.0.1",
                "POST",
                "/push/user%3A1001",
                &[("Authorization", &authorization)],
                Some(&body),
            )?;
            match response.status {
                200 => accepted += 1,
                503 => busy += 1,
                404 => {}
                status => anyhow::bail!(
                    "push returned {status}: {}",
                    String::from_utf8_lossy(&response.body)
                ),
            }
        }
        let timeout = metric(
            placement,
            if writing { WRITE_COUNTER } else { READ_COUNTER },
        )?;
        if timeout > if writing { write_before } else { idle_before } {
            break;
        }
        ensure!(
            started.elapsed() < window,
            "{} timeout counter did not increase within {window:?}; accepted={accepted}, busy={busy}",
            if writing { "write" } else { "read" }
        );
        std::thread::sleep(POLL);
    }
    let counter_elapsed = started.elapsed();
    // 槽位由下一次准入按需回收；先证明旧 uid 已摘除，再用上限为 1 的新准入证明槽位可复用。
    wait(window.saturating_sub(started.elapsed()), || {
        let response = http::request_with_headers_to(
            "127.0.0.1",
            placement.http,
            "127.0.0.1",
            "POST",
            "/push/user%3A1001",
            &[("Authorization", &authorization)],
            Some(br#"{"text":"route-probe"}"#),
        )?;
        ensure!(
            response.status == 404,
            "old uid still routed: {}",
            response.status
        );
        Ok(())
    })?;
    ensure!(
        started.elapsed() < window,
        "reclamation exceeded {window:?}"
    );
    if writing {
        ensure!(
            accepted > 0 && busy > 0,
            "no evidence of unread output backlog: accepted={accepted}, busy={busy}"
        );
        ensure!(
            metric(placement, READ_COUNTER)? == idle_before,
            "read-idle path won instead of the writer"
        );
    } else {
        ensure!(
            metric(placement, WRITE_COUNTER)? == write_before,
            "idle connection unexpectedly hit write deadline"
        );
    }
    let dropped = placement.dropped()?;
    ensure!(dropped > 0, "DROP rules never matched packets");
    placement.filter(false)?;
    drop(socket);
    let mut fresh = None;
    wait(window.saturating_sub(started.elapsed()), || {
        fresh = Some(open(placement, signer)?);
        Ok(())
    })?;
    let mut fresh = fresh.context("fresh connection missing")?;
    let reclaimed_elapsed = started.elapsed();
    ensure!(
        reclaimed_elapsed < window,
        "new admission exceeded {window:?}"
    );
    fresh.send_text(r#"{"text":"after-blackhole"}"#)?;
    ensure!(
        String::from_utf8_lossy(fresh.recv()?.bytes()).contains("after-blackhole"),
        "fresh WebSocket failed round-trip"
    );
    fresh.close_normally()?;
    println!(
        "PASS ws-blackhole {}: counter at {:.3}s, reclaimed within {:.3}s < {}s; accepted={accepted}, busy={busy}, dropped={dropped}; fresh round-trip PASS",
        if writing { "write" } else { "read" },
        counter_elapsed.as_secs_f64(),
        reclaimed_elapsed.as_secs_f64(),
        window.as_secs()
    );
    Ok(())
}

fn open(placement: &Placement, signer: &Signer) -> Result<WsClient> {
    let token = signer.user("1001")?;
    let mut socket = WsClient::connect_with_bearer(
        "127.0.0.1",
        placement.ws,
        "127.0.0.1",
        "/ws",
        Some(&token),
        IO,
    )?;
    ensure!(
        socket.recv()?.bytes() == b"bound to uid and joined lobby",
        "missing bind confirmation"
    );
    Ok(socket)
}

fn metric(placement: &Placement, name: &str) -> Result<f64> {
    let response = http::request_to(
        "127.0.0.1",
        placement.management,
        "127.0.0.1",
        "GET",
        "/metrics",
        None,
    )?;
    ensure!(
        response.status == 200,
        "metrics returned {}",
        response.status
    );
    let text = std::str::from_utf8(&response.body)?;
    text.lines()
        .find_map(|line| line.strip_prefix(name)?.strip_prefix(' '))
        .with_context(|| format!("missing metric {name}"))?
        .trim()
        .parse()
        .context("invalid metric")
}

fn wait(within: Duration, mut probe: impl FnMut() -> Result<()>) -> Result<()> {
    let start = Instant::now();
    loop {
        match probe() {
            Ok(()) => return Ok(()),
            Err(error) if start.elapsed() >= within => return Err(error),
            Err(_) => std::thread::sleep(POLL),
        }
    }
}
