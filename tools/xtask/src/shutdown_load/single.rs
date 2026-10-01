use super::load::{exchange, tally, Counts, Load, Outcome, Reply, Sample};
use super::ws::WsLoad;
use super::{expect_result, sigterm_and_wait, submit_sleep, wait_status, Fixture};
use crate::rooms_cluster::spawn::Cluster;
use crate::rooms_cluster::window::wait_converged;
use anyhow::{ensure, Result};
use std::time::{Duration, Instant};

/// 在途持久任务在停机时由 Task drain 等它跑完；时长必须远小于 12 秒 lifecycle 窗口，超出即按合同非零退出。
const DRAINED_TASK_MS: u64 = 2_500;
/// 长轮询 `/tasks/{id}/result` 在 SIGTERM 时仍在途，必须落在约 1.2 秒的 HTTP drain 切片之内。
const POLLED_TASK_MS: u64 = 800;
const POLL_HEAD_START: Duration = Duration::from_millis(150);
const WARM_UP: Duration = Duration::from_secs(1);
const WS_SUBJECTS: [&str; 2] = ["2001", "2002"];

pub fn run(fixture: &Fixture, cluster: &mut Cluster) -> Result<()> {
    wait_converged(&fixture.client, cluster, 1)?;
    let port = cluster.nodes[0].http;
    let tokens = WS_SUBJECTS
        .iter()
        .map(|subject| fixture.signer.user(subject))
        .collect::<Result<Vec<_>>>()?;
    let ws = WsLoad::start(port, tokens)?;
    let load = Load::start(&[port], 2, Duration::from_millis(40));
    std::thread::sleep(WARM_UP);

    let drained = submit_sleep(&fixture.client, port, DRAINED_TASK_MS)?;
    wait_status(&fixture.client, port, &drained, "running")?;
    let polled = submit_sleep(&fixture.client, port, POLLED_TASK_MS)?;
    let operator = fixture.operator.clone();
    let path = format!("/tasks/{polled}/result");
    let poll = std::thread::spawn(move || exchange(port, "GET", &path, Some(operator.as_str())));
    std::thread::sleep(POLL_HEAD_START);

    ws.park()?;
    let signalled = Instant::now();
    let child = cluster.nodes[0].child().expect("node 0 runs");
    let exit = sigterm_and_wait(child)?;
    let samples = load.finish();
    let echoes = ws.finish()?;
    let poll = poll.join().expect("long-poll thread panicked");

    check_long_poll(&poll)?;
    let (before, after) = check_samples(&samples, signalled)?;
    ensure!(
        echoes.iter().all(|count| *count > 0),
        "a WebSocket made no round trip before SIGTERM: {echoes:?}"
    );
    println!(
        "shutdown-load single: exit 0 after {exit:?}; HTTP before SIGTERM {before:?}, after {after:?}; WebSocket echoes {echoes:?} then server Close; in-flight long-poll 200"
    );

    cluster.nodes[0].forget();
    cluster.relaunch(0)?;
    wait_converged(&fixture.client, cluster, 1)?;
    expect_result(&fixture.client, port, &drained, DRAINED_TASK_MS)?;
    wait_status(&fixture.client, port, &polled, "succeeded")?;
    println!("shutdown-load single: restarted process reads both persistent Tasks as succeeded");
    Ok(())
}

fn check_long_poll(reply: &Reply) -> Result<()> {
    ensure!(
        reply.outcome == Outcome::Status(200),
        "in-flight result long-poll ended with {:?}",
        reply.outcome
    );
    let body: serde_json::Value = serde_json::from_slice(&reply.body)?;
    ensure!(
        body["outcome"] == "succeeded" && body["value"] == POLLED_TASK_MS,
        "in-flight result long-poll returned {body}"
    );
    Ok(())
}

/// SIGTERM 之前发出的请求已被接纳或至少已在 listener 队列里，只允许 200 或 admission 的 503；
/// 之后发出的请求还允许连不上与无响应字节（listener 关闭时队列里的连接被 RST），只计数。
/// 任何阶段都不允许其他状态码与被截断的响应。
fn check_samples(samples: &[Sample], signalled: Instant) -> Result<(Counts, Counts)> {
    let contract = |outcome: Outcome| matches!(outcome, Outcome::Status(200 | 503));
    for sample in samples {
        let allowed = if sample.start < signalled {
            contract(sample.outcome)
        } else {
            contract(sample.outcome)
                || matches!(sample.outcome, Outcome::Unreachable | Outcome::NoResponse)
        };
        ensure!(
            allowed,
            "HTTP request started {:?} {} SIGTERM ended with {:?}",
            sample.start.max(signalled) - sample.start.min(signalled),
            if sample.start < signalled {
                "before"
            } else {
                "after"
            },
            sample.outcome
        );
    }
    let before = tally(samples.iter().filter(|sample| sample.start < signalled));
    let after = tally(samples.iter().filter(|sample| sample.start >= signalled));
    ensure!(
        before.get(&Outcome::Status(200)).copied().unwrap_or(0) >= 10,
        "load sent too few requests before SIGTERM: {before:?}"
    );
    Ok((before, after))
}
