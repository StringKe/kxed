use super::spawn::{self, ClusterNodes, PORT_HTTP_A, PORT_HTTP_B};
use super::{body_text, delete, get, json_string, json_u64, post};
use anyhow::{bail, ensure, Result};
use std::time::{Duration, Instant};

const UNKNOWN_TASK_ID: &str = "00000000000000000000000000000001";
const NON_TERMINAL: [&str; 3] = ["scheduled", "queued", "running"];

pub(super) fn assert_cross_process_control(nodes: &mut ClusterNodes) -> Result<()> {
    let long = submit_sleep(PORT_HTTP_A, 8_000)?;
    assert_peer_sees_non_terminal_status(&long)?;
    assert_peer_cancel_is_authoritative(&long)?;
    assert_peer_reads_real_result()?;
    assert_unknown_id_is_not_found()?;
    assert_dead_owner_is_not_forged(nodes)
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

/// 非 coordinator 进程必须能解析出这条 Task 并读到非终态状态：既不能报不存在，
/// 也不能编造一个终态。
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

/// 取消由非 coordinator 发起，结论必须在 owner 上落地。重复取消是幂等的：
/// 已取消的记录仍回 `cancelled`，不改写终态也不报错。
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

/// 非 coordinator 读到的是 owner 的真实结果值，不是「记录存在即成功」的占位。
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
        std::thread::sleep(Duration::from_millis(200));
    }
}

/// 已经成功的 Task 被取消时必须如实回 `too_late` 并带上真实终态，
/// 不能把「取消到达得太晚」写成取消成功。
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

/// owner 进程被 SIGKILL 后，剩下的进程既不知道执行结果也没有接管资格：只能回
/// 503（owner 不可达）或 404（成员已被驱逐），200 等于替死掉的进程编造终态。
fn assert_dead_owner_is_not_forged(nodes: &mut ClusterNodes) -> Result<()> {
    let id = submit_sleep(PORT_HTTP_A, 8_000)?;
    spawn::send_sigkill(&nodes.process_a)?;
    let _ = nodes.process_a.wait();
    let deadline = Instant::now() + Duration::from_secs(5);
    let mut observed = 0_usize;
    while Instant::now() < deadline {
        let response = get(PORT_HTTP_B, &format!("/tasks/{id}"))?;
        let body = body_text(&response)?;
        ensure!(
            response.status == 503 || response.status == 404,
            "node B answered {} for a task whose owner was killed: {body}",
            response.status
        );
        observed += 1;
        std::thread::sleep(Duration::from_millis(200));
    }
    ensure!(
        observed >= 3,
        "only {observed} probes ran after the owner was killed"
    );
    Ok(())
}
