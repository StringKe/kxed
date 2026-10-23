use super::load::{longest_gap, tally, Load, Outcome};
use super::{expect_result, presence, sigterm_and_wait, submit_sleep, Fixture};
use crate::rooms_cluster::spawn::Cluster;
use crate::rooms_cluster::window::wait_converged;
use anyhow::{bail, ensure, Context, Result};
use std::time::Duration;

/// `deploy/k8s/app` 的 Deployment：3 副本、quorum 2、`maxUnavailable: 1`、`maxSurge: 0`。
const REPLICAS: usize = 3;
/// 本地端点摘除是同步的，没有 kube-proxy 与 Ingress 的传播延迟，preStop 停顿从 5 秒缩短。
const PRE_STOP: Duration = Duration::from_secs(1);
const TASK_MS: u64 = 1_500;
const MAX_GAP: Duration = Duration::from_secs(2);

pub fn run(fixture: &Fixture, cluster: &mut Cluster) -> Result<()> {
    wait_converged(&fixture.client, cluster, REPLICAS)?;
    let ports: Vec<u16> = cluster.nodes.iter().map(|node| node.http).collect();
    let load = Load::start(&ports, 2, Duration::from_millis(40));
    let mut tasks = Vec::new();
    for (index, &port) in ports.iter().enumerate().take(REPLICAS) {
        let via = ports[(index + 1) % REPLICAS];
        let (socket, uid) = presence::bind(fixture, port, via, index)?;
        tasks.push(submit_sleep(&fixture.client, port, TASK_MS)?);
        load.remove(port);
        std::thread::sleep(PRE_STOP);
        let child = cluster.nodes[index].child().expect("replica runs");
        let closed = presence::await_close(socket);
        let exit = sigterm_and_wait(child)?;
        match closed.join() {
            Ok(result) => result.with_context(|| format!("replica {index} WebSocket close"))?,
            Err(_) => bail!("replica {index} WebSocket close thread panicked"),
        }
        let unrouted = presence::offline(fixture, via, &uid)?;
        cluster.nodes[index].forget();
        cluster.relaunch(index)?;
        wait_converged(&fixture.client, cluster, REPLICAS)?;
        // 替换进程沿用同一端口，旧连接的 uid 不能经它或其余进程路由到新进程上。
        presence::offline(fixture, via, &uid)?;
        presence::offline(fixture, port, &uid)?;
        load.add(port);
        println!(
            "shutdown-load rolling: replica {index} exited 0 after {exit:?}, its uid had no route {unrouted:?} later, and its replacement is ready"
        );
    }
    let samples = load.finish();
    let counts = tally(samples.iter());
    ensure!(
        counts
            .keys()
            .all(|outcome| *outcome == Outcome::Status(200)),
        "rolling replacement exposed failures to load-balanced traffic: {counts:?}"
    );
    let gap = longest_gap(&samples);
    ensure!(
        gap <= MAX_GAP,
        "load saw no successful response for {gap:?} during the rollout"
    );
    for id in &tasks {
        expect_result(&fixture.client, ports[0], id, TASK_MS)?;
    }
    println!(
        "shutdown-load rolling: {} requests all 200, longest gap between successes {gap:?}; {} persistent Tasks succeeded",
        samples.len(),
        tasks.len()
    );
    Ok(())
}
