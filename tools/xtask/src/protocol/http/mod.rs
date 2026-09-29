mod local;
mod response;

use super::{retry, Options};
use anyhow::{bail, ensure, Context, Result};
use std::io::{Read, Write};
use std::net::TcpStream;
use std::time::Duration;

pub(crate) use local::request_within;
pub(crate) use response::parse;
pub use response::Response;

const MAX_HTTP_RESPONSE_BYTES: u64 = 2 * 1_024 * 1_024;

pub fn check(options: &Options) -> Result<()> {
    retry("HTTP readiness", Duration::from_secs(30), || {
        let response = operations(options, "/readyz")?;
        ensure!(
            response.status == 200,
            "readiness returned {}",
            response.status
        );
        ensure!(response.body == b"ready", "unexpected readiness body");
        Ok(())
    })?;
    check_operations_isolation(options)?;
    let root = ok(options, "GET", "/", None)?;
    ensure!(
        contains(&root, b"HTTP + WebSocket + TCP + UDP + Task + Event"),
        "root response omitted the protocol contract"
    );
    let audit = ok(
        options,
        "POST",
        "/audit",
        Some(br#"{"text":"protocol-smoke"}"#),
    )?;
    ensure!(
        audit.starts_with(b"accepted; local audit count="),
        "unexpected audit response"
    );
    let computed = ok_response(
        options,
        "POST",
        "/compute",
        Some(br#"{"text":" protocol smoke "}"#),
    )?;
    ensure!(
        computed.body == b"PROTOCOL SMOKE\n",
        "unexpected compute response"
    );
    let mapper_pids = computed
        .headers
        .get("x-kxed-mapper-pids")
        .context("compute response omitted x-kxed-mapper-pids")?
        .parse::<usize>()
        .context("compute response had an invalid mapper PID count")?;
    ensure!(
        mapper_pids >= options.min_mapper_pids,
        "compute used {mapper_pids} mapper PID(s), expected at least {}",
        options.min_mapper_pids
    );
    check_jobs(options)?;
    check_metrics(options)
}

fn check_jobs(options: &Options) -> Result<()> {
    let body = br#"{"text":"protocol-smoke-report"}"#;
    let immediate = ok(options, "POST", "/jobs/http-smoke-immediate", Some(body))?;
    ensure!(
        immediate == b"queued\n",
        "unexpected immediate Task response"
    );
    let delayed = ok(
        options,
        "POST",
        "/jobs/http-smoke-delayed?delay_ms=50",
        Some(body),
    )?;
    ensure!(delayed == b"queued\n", "unexpected delayed Task response");
    let invalid = authorized(
        options,
        "POST",
        "/jobs/http-smoke-invalid?delay_ms=60001",
        Some(body),
    )?;
    ensure!(
        invalid.status == 400,
        "out-of-range delayed Task returned {}",
        invalid.status
    );
    Ok(())
}

/// 配了独立运维端口的进程会把三个 ops endpoint 从公网 router 上摘掉；只有公网真的
/// 不再作答，端口隔离才成立，否则 `/metrics` 仍然跟着业务面走进 LB。
fn check_operations_isolation(options: &Options) -> Result<()> {
    if options.management_port.is_none() {
        return Ok(());
    }
    for path in ["/healthz", "/readyz", "/metrics"] {
        let response = request(options, "GET", path, None)?;
        ensure!(
            response.status == 404,
            "public listener still served {path} with {}",
            response.status
        );
    }
    Ok(())
}

pub(crate) fn operations(options: &Options, path: &str) -> Result<Response> {
    match options.management_port {
        Some(port) => request_to(
            &options.management_host,
            port,
            &options.http_host,
            "GET",
            path,
            None,
        ),
        None => request(options, "GET", path, None),
    }
}

fn check_metrics(options: &Options) -> Result<()> {
    let response = operations(options, "/metrics")?;
    if options.public_metrics_denied && options.management_port.is_none() {
        ensure!(
            matches!(response.status, 403 | 404),
            "public metrics returned {}",
            response.status
        );
        return Ok(());
    }
    ensure!(
        response.status == 200,
        "metrics returned {}",
        response.status
    );
    for metric in [
        "kxed_ready 1",
        "kxed_connections",
        "kxed_fabric_sessions",
        "kxed_fabric_live_nodes",
        "kxed_presence_uids",
        "kxed_task_started_total",
        "kxed_task_terminal_total",
        "kxed_task_ready_items",
        "full_backend_audit_events_total",
    ] {
        ensure!(
            contains(&response.body, metric.as_bytes()),
            "metrics omitted {metric}"
        );
    }
    if options.public_only {
        ensure!(
            contains(&response.body, b"kxed_ready 1\n"),
            "public-only process is not ready"
        );
    }
    Ok(())
}

pub fn check_cron(options: &Options) -> Result<()> {
    retry("Cron fire", Duration::from_secs(35), || {
        let response = operations(options, "/metrics")?;
        ensure!(
            response.status == 200,
            "metrics returned {}",
            response.status
        );
        let metrics = response.body;
        let accepted = metric_value(
            &metrics,
            "kxed_task_cron_occurrence_total{outcome=\"accepted\"}",
        )?;
        let started = metric_value(
            &metrics,
            "kxed_task_started_total{mode=\"normal\",trigger=\"cron\"}",
        )?;
        ensure!(
            accepted > 0.0 && started > 0.0,
            "Cron accepted {accepted} occurrences and started {started} Tasks"
        );
        Ok(())
    })
}

pub fn request(
    options: &Options,
    method: &str,
    path: &str,
    body: Option<&[u8]>,
) -> Result<Response> {
    request_to(
        &options.host,
        options.http_port,
        &options.http_host,
        method,
        path,
        body,
    )
}

/// 业务路由都要求 operator JWT；运维路径与公开页面仍走不带凭据的 `request`。
pub fn authorized(
    options: &Options,
    method: &str,
    path: &str,
    body: Option<&[u8]>,
) -> Result<Response> {
    bearer(options, &options.signer.operator()?, method, path, body)
}

pub fn bearer(
    options: &Options,
    token: &str,
    method: &str,
    path: &str,
    body: Option<&[u8]>,
) -> Result<Response> {
    let authorization = format!("Bearer {token}");
    request_with_headers_to(
        &options.host,
        options.http_port,
        &options.http_host,
        method,
        path,
        &[("Authorization", &authorization)],
        body,
    )
}

pub fn request_to(
    host: &str,
    port: u16,
    host_header: &str,
    method: &str,
    path: &str,
    body: Option<&[u8]>,
) -> Result<Response> {
    request_with_headers_to(host, port, host_header, method, path, &[], body)
}

pub fn request_with_headers_to(
    host: &str,
    port: u16,
    host_header: &str,
    method: &str,
    path: &str,
    headers: &[(&str, &str)],
    body: Option<&[u8]>,
) -> Result<Response> {
    let stream = connect(host, port, Duration::from_secs(3))?;
    exchange(stream, host_header, method, path, headers, body)
}

fn connect(host: &str, port: u16, timeout: Duration) -> Result<TcpStream> {
    let stream = TcpStream::connect((host, port))
        .with_context(|| format!("could not connect to {host}:{port}"))?;
    stream.set_read_timeout(Some(timeout))?;
    stream.set_write_timeout(Some(timeout))?;
    Ok(stream)
}

fn exchange(
    mut stream: TcpStream,
    host_header: &str,
    method: &str,
    path: &str,
    headers: &[(&str, &str)],
    body: Option<&[u8]>,
) -> Result<Response> {
    let peer = stream.peer_addr()?;
    let body = body.unwrap_or_default();
    write!(
        stream,
        "{method} {path} HTTP/1.1\r\nHost: {host_header}\r\nConnection: close\r\n"
    )?;
    let mut has_content_type = false;
    for (name, value) in headers {
        if name.eq_ignore_ascii_case("content-type") {
            has_content_type = true;
        }
        write!(stream, "{name}: {value}\r\n")?;
    }
    if !body.is_empty() {
        if !has_content_type {
            write!(stream, "Content-Type: application/json\r\n")?;
        }
        write!(stream, "Content-Length: {}\r\n", body.len())?;
    }
    stream.write_all(b"\r\n")?;
    stream.write_all(body)?;
    stream.flush()?;
    let mut raw = Vec::new();
    stream
        .take(MAX_HTTP_RESPONSE_BYTES + 1)
        .read_to_end(&mut raw)
        .with_context(|| format!("reading {method} {path} response from {peer}"))?;
    ensure!(
        raw.len() as u64 <= MAX_HTTP_RESPONSE_BYTES,
        "HTTP response exceeded 2 MiB"
    );
    response::parse(&raw)
}

pub fn ok(options: &Options, method: &str, path: &str, body: Option<&[u8]>) -> Result<Vec<u8>> {
    Ok(ok_response(options, method, path, body)?.body)
}

fn ok_response(
    options: &Options,
    method: &str,
    path: &str,
    body: Option<&[u8]>,
) -> Result<Response> {
    let response = authorized(options, method, path, body)?;
    ensure!(
        response.status == 200,
        "{method} {path} returned {} with {:?}",
        response.status,
        String::from_utf8_lossy(&response.body)
    );
    Ok(response)
}

fn metric_value(payload: &[u8], name: &str) -> Result<f64> {
    let payload = std::str::from_utf8(payload)?;
    for line in payload.lines() {
        if let Some(value) = line.strip_prefix(&format!("{name} ")) {
            return Ok(value.parse()?);
        }
    }
    bail!("metric {name} is absent")
}

fn contains(haystack: &[u8], needle: &[u8]) -> bool {
    haystack
        .windows(needle.len())
        .any(|window| window == needle)
}
