use super::spawn::{ClusterNodes, PORT_HTTP_A, PORT_HTTP_B};
use super::{body_text, cron, delete, get, json_string, json_u64, metric, post};
use crate::support;
use anyhow::{bail, ensure, Result};
use std::time::{Duration, Instant};

const UNKNOWN_TASK_ID: &str = "00000000000000000000000000000001";
const NON_TERMINAL: [&str; 3] = ["scheduled", "queued", "running"];

const RECOVERED_SLEEP_MS: u64 = 2_000;

pub(super) fn assert_cross_process_control() -> Result<()> {
    let long = submit_sleep(PORT_HTTP_A, 8_000)?;
    assert_peer_sees_non_terminal_status(&long)?;
    assert_peer_cancel_is_authoritative(&long)?;
    assert_peer_reads_real_result()?;
    assert_unknown_id_is_not_found()
}

fn submit_sleep(port: u16, millis: u64) -> Result<String> {
    let response = post(port, &format!("/tasks/sleep?ms={millis}"))?;
    let body = body_text(&response)?;
    ensure!(
        response.status == 200,
        "submit on {port} returned {} body {body}",
        response.status
    );
    json_string(&body, "id")
}

fn assert_peer_sees_non_terminal_status(id: &str) -> Result<()> {
    let deadline = Instant::now() + Duration::from_secs(3);
    let mut last = String::new();
    while Instant::now() < deadline {
        let response = get(PORT_HTTP_B, &format!("/tasks/{id}"))?;
        let body = body_text(&response)?;
        if response.status == 200 {
            let status = json_string(&body, "status")?;
            ensure!(
                NON_TERMINAL.contains(&status.as_str()),
                "node B reported terminal status {status} for a running task"
            );
            return Ok(());
        }
        last = format!("{} {body}", response.status);
        std::thread::sleep(Duration::from_millis(100));
    }
    bail!("node B did not resolve the task within 3s: {last}")
}

fn assert_peer_cancel_is_authoritative(id: &str) -> Result<()> {
    expect_cancel(PORT_HTTP_B, id, "cancelled")?;
    let response = get(PORT_HTTP_A, &format!("/tasks/{id}/result"))?;
    let body = body_text(&response)?;
    ensure!(
        response.status == 200,
        "owner result returned {} body {body}",
        response.status
    );
    let outcome = json_string(&body, "outcome")?;
    ensure!(
        outcome == "cancelled",
        "owner reported outcome {outcome} after a peer cancel"
    );
    expect_cancel(PORT_HTTP_B, id, "cancelled")
}

fn expect_cancel(port: u16, id: &str, expected: &str) -> Result<()> {
    let response = delete(port, &format!("/tasks/{id}"))?;
    let body = body_text(&response)?;
    ensure!(
        response.status == 200,
        "cancel on {port} returned {} body {body}",
        response.status
    );
    let outcome = json_string(&body, "cancel")?;
    ensure!(
        outcome == expected,
        "cancel on {port} reported {outcome}, expected {expected}"
    );
    Ok(())
}

fn assert_peer_reads_real_result() -> Result<()> {
    let id = submit_sleep(PORT_HTTP_A, 300)?;
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let response = get(PORT_HTTP_B, &format!("/tasks/{id}/result"))?;
        let body = body_text(&response)?;
        if response.status == 200 {
            let outcome = json_string(&body, "outcome")?;
            ensure!(outcome == "succeeded", "peer read outcome {outcome}");
            let value = json_u64(&body, "value")?;
            ensure!(value == 300, "peer read value {value}, expected 300");
            return assert_cancel_after_success_is_too_late(&id);
        }
        ensure!(
            response.status == 503 && Instant::now() < deadline,
            "peer result returned {} body {body}",
            response.status
        );
        std::thread::sleep(Duration::from_millis(50));
    }
}

fn assert_cancel_after_success_is_too_late(id: &str) -> Result<()> {
    let response = delete(PORT_HTTP_B, &format!("/tasks/{id}"))?;
    let body = body_text(&response)?;
    ensure!(
        response.status == 200,
        "cancel after success returned {} body {body}",
        response.status
    );
    let cancel = json_string(&body, "cancel")?;
    ensure!(
        cancel == "too_late",
        "cancel after success reported {cancel}"
    );
    let status = json_string(&body, "status")?;
    ensure!(
        status == "succeeded",
        "too_late carried status {status} instead of succeeded"
    );
    Ok(())
}

fn assert_unknown_id_is_not_found() -> Result<()> {
    let response = get(PORT_HTTP_B, &format!("/tasks/{UNKNOWN_TASK_ID}"))?;
    ensure!(
        response.status == 404,
        "unknown task id returned {}",
        response.status
    );
    Ok(())
}

/// 返回存活进程端口与它在 SIGKILL 之后的 Cron tick 基线。
pub(super) fn assert_executor_failure_is_recovered(nodes: &mut ClusterNodes) -> Result<(u16, f64)> {
    let id = submit_sleep(PORT_HTTP_A, RECOVERED_SLEEP_MS)?;
    let executor = wait_for_sleep_executor(&id)?;
    let (process, survivor) = if executor == PORT_HTTP_A {
        (&mut nodes.process_a, PORT_HTTP_B)
    } else {
        (&mut nodes.process_b, PORT_HTTP_A)
    };
    support::process::send_sigkill(process)?;
    process.wait()?;
    let ticks_at_kill = cron::survivor_ticks(survivor)?;
    let deadline = Instant::now() + Duration::from_secs(15);
    let first = survivor_status(survivor, &id)?;
    ensure!(
        NON_TERMINAL.contains(&first.as_str()),
        "task {id} was already {first} when executor {executor} was killed, so recovery was not exercised"
    );
    while Instant::now() < deadline {
        let status = survivor_status(survivor, &id)?;
        if status == "succeeded" {
            let response = get(survivor, &format!("/tasks/{id}/result"))?;
            let body = body_text(&response)?;
            ensure!(response.status == 200, "recovered result: {body}");
            ensure!(json_string(&body, "outcome")? == "succeeded");
            ensure!(json_u64(&body, "value")? == RECOVERED_SLEEP_MS);
            return Ok((survivor, ticks_at_kill));
        }
        ensure!(
            NON_TERMINAL.contains(&status.as_str()),
            "unexpected recovered status: {status}"
        );
        std::thread::sleep(Duration::from_millis(50));
    }
    bail!("task {id} did not recover within 15s after executor {executor} was killed")
}

fn survivor_status(survivor: u16, id: &str) -> Result<String> {
    let response = get(survivor, &format!("/tasks/{id}"))?;
    let body = body_text(&response)?;
    ensure!(
        response.status == 200,
        "survivor lost persistent task {id}: {} {body}",
        response.status
    );
    json_string(&body, "status")
}

fn wait_for_sleep_executor(id: &str) -> Result<u16> {
    let deadline = Instant::now() + Duration::from_secs(3);
    let mut candidate = None;
    let mut consecutive = 0;
    while Instant::now() < deadline {
        let response = get(PORT_HTTP_A, &format!("/tasks/{id}"))?;
        let status = json_string(&body_text(&response)?, "status")?;
        let running_a = metric(PORT_HTTP_A, "kxed_task_running")?;
        let running_b = metric(PORT_HTTP_B, "kxed_task_running")?;
        let observed = match (status.as_str(), running_a, running_b) {
            ("running", 1.0, 0.0) => Some(PORT_HTTP_A),
            ("running", 0.0, 1.0) => Some(PORT_HTTP_B),
            _ => None,
        };
        if observed == candidate && observed.is_some() {
            consecutive += 1;
        } else {
            candidate = observed;
            consecutive = 1;
        }
        // 跨多个采样窗口确认唯一长任务，排除瞬时 Cron 对 running 指标的干扰。
        if consecutive >= 3 {
            return candidate.ok_or_else(|| anyhow::anyhow!("sleep executor was not observed"));
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    bail!("task {id} did not expose a stable execution process within 3s")
}
