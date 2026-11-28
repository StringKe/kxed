mod cron;
mod reconcile;
pub(crate) mod spawn;
mod tasks;

use crate::protocol::http::{self, Response};
use crate::support;
use anyhow::{bail, ensure, Context, Result};
use serde_json::Value;
use std::path::Path;
use std::time::{Duration, Instant};

const READY_TIMEOUT: Duration = Duration::from_secs(30);

pub fn run() -> Result<()> {
    if !cfg!(unix) {
        bail!("task-cluster-smoke requires POSIX signal semantics");
    }
    spawn::require_ports_available()?;
    let binary = spawn::build_example()?;
    spawn::require_ports_available()?;

    let temp_dir = tempfile::Builder::new()
        .prefix("kxed-task-cluster-smoke-")
        .tempdir()?;
    let log_dir = temp_dir.path().join("logs");
    std::fs::create_dir_all(&log_dir)?;

    let mut nodes = spawn::spawn_nodes(&binary, &log_dir)?;
    let result = assertions(&mut nodes);
    if let Err(error) = result {
        spawn::force_cleanup(&mut nodes);
        print_log("Node A", &nodes.log_a);
        print_log("Node B", &nodes.log_b);
        return Err(error);
    }
    spawn::require_ports_available()?;
    println!("PASS: task-cluster-smoke");
    Ok(())
}

fn assertions(nodes: &mut spawn::ClusterNodes) -> Result<()> {
    wait_for_cluster()?;
    cron::assert_cluster_wide_cancellation(tasks::assert_cross_process_control)?;
    reconcile::assert_forwarded_checkpoint_and_snooze(nodes)?;
    let schedule = cron::create_schedule(spawn::http_a())?;
    let (survivor, ticks_at_kill) = tasks::assert_executor_failure_is_recovered(nodes)?;
    cron::assert_survivor_continues_schedule(survivor, ticks_at_kill, &schedule)?;
    // 关停预算是进程级 shutdown_timeout，断言窗口必须比它宽。
    let process = if survivor == spawn::http_a() {
        &mut nodes.process_a
    } else {
        &mut nodes.process_b
    };
    support::process::stop_cleanly(process, Duration::from_secs(20))
}

/// 承载 Resident 的进程要等接管门控第一次放行（默认 7.5s）才返回 200，窗口覆盖汇合加一个接管跨度。
fn wait_for_cluster() -> Result<()> {
    let deadline = Instant::now() + READY_TIMEOUT;
    for port in [spawn::http_a(), spawn::http_b()] {
        let mut converged = false;
        while Instant::now() < deadline {
            if ready_with_two_nodes(port) {
                converged = true;
                break;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        ensure!(
            converged,
            "port {port} did not report readyz and 2 live nodes within {}s",
            READY_TIMEOUT.as_secs()
        );
    }
    Ok(())
}

fn ready_with_two_nodes(port: u16) -> bool {
    let Ok(response) = get(port, "/readyz") else {
        return false;
    };
    if response.status != 200 {
        return false;
    }
    metric(port, "kxed_fabric_live_nodes").is_ok_and(|value| value == 2.0)
}

pub(super) fn get(port: u16, path: &str) -> Result<Response> {
    operator_request(port, "GET", path)
}

pub(super) fn post(port: u16, path: &str) -> Result<Response> {
    operator_request(port, "POST", path)
}

pub(super) fn delete(port: u16, path: &str) -> Result<Response> {
    operator_request(port, "DELETE", path)
}

/// Task 与 Cron 控制面只接受 operator JWT；token 在 `spawn_nodes` 生成本轮随机密钥时签发。
fn operator_request(port: u16, method: &str, path: &str) -> Result<Response> {
    let token = spawn::OPERATOR_TOKEN
        .get()
        .context("cluster nodes were not spawned")?;
    let authorization = format!("Bearer {token}");
    let headers = [("Authorization", authorization.as_str())];
    crate::support::rate_limit::retry_rate_limited(|| {
        http::request_with_headers_to("127.0.0.1", port, "127.0.0.1", method, path, &headers, None)
    })
}

pub(super) fn body_text(response: &Response) -> Result<String> {
    let text = std::str::from_utf8(&response.body).context("HTTP body was not UTF-8")?;
    Ok(text.to_owned())
}

pub(super) fn json_string(body: &str, key: &str) -> Result<String> {
    json_value(body)?
        .get(key)
        .and_then(Value::as_str)
        .map(str::to_owned)
        .with_context(|| format!("response has no string field {key}: {body}"))
}

pub(super) fn json_u64(body: &str, key: &str) -> Result<u64> {
    json_value(body)?
        .get(key)
        .and_then(Value::as_u64)
        .with_context(|| format!("response has no integer field {key}: {body}"))
}

fn json_value(body: &str) -> Result<Value> {
    serde_json::from_str(body).with_context(|| format!("response was not JSON: {body}"))
}

pub(super) fn metric(port: u16, name: &str) -> Result<f64> {
    scrape(port, name)?.with_context(|| format!("metric {name} is absent on port {port}"))
}

/// 应用用 `counter!` 记的计数在首次加一之前没有序列，按 0 计；框架指标仍走 `metric` 检查存在性。
pub(super) fn app_counter(port: u16, name: &str) -> Result<f64> {
    Ok(scrape(port, name)?.unwrap_or(0.0))
}

fn scrape(port: u16, name: &str) -> Result<Option<f64>> {
    let response = get(port, "/metrics")?;
    ensure!(
        response.status == 200,
        "metrics on {port} returned {}",
        response.status
    );
    let text = body_text(&response)?;
    let prefix = format!("{name} ");
    for line in text.lines() {
        if let Some(value) = line.strip_prefix(&prefix) {
            return Ok(Some(value.trim().parse()?));
        }
    }
    Ok(None)
}

fn print_log(name: &str, path: &Path) {
    eprintln!("=== {name} Log ===");
    eprintln!("{}", support::failure_log_tail(path));
}
