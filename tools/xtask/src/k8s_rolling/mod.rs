//! `deploy/k8s/app` 在真实 kind 集群上的滚动发布：宿主经 NodePort 持续发请求与持久 Task 时执行 `rollout restart`，判据与代表范围见 `docs/maintainers/RELIABILITY.md` 的停机、滚动发布与新旧版本混跑一节。

mod cluster;
mod diagnostics;
mod traffic;
mod verdict;
mod watch;

use crate::rooms_cluster::client::Client;
use crate::shutdown_load::{expect_result_for, submit_sleep};
use crate::support::{self, ports::Ports};
use anyhow::{Result, ensure};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};
use watch::Watch;

const CLUSTER: &str = "kxed-rolling";
const CONTEXT: &str = "kind-kxed-rolling";
const NAMESPACE: &str = "kxed";
const IMAGE: &str = "kxed-full-backend:local";
const SERVICE: &str = "kxed-rolling-http";
const NODE_PORT: u16 = 30080;
const APP_SELECTOR: &str =
    "app.kubernetes.io/name=kxed-example-full-backend,app.kubernetes.io/component=app";
const REPLICAS: usize = 3;
const WARM_UP: Duration = Duration::from_secs(2);
const TASK_MS: u64 = 3_000;
const SUBMIT_PACE: Duration = Duration::from_millis(700);
const GONE_WINDOW: Duration = Duration::from_secs(60);
const TAIL: Duration = Duration::from_secs(3);
/// 被打断的持久 Task 可能要等租约到期由其他 Pod 接管，窗口按接管而不是正常完成留。
const RESULT_WINDOW: Duration = Duration::from_secs(90);
/// `deploy/k8s/app` 不覆盖 `server.shutdown.drain_delay`，取框架缺省。
const DRAIN_DELAY_SECS: i64 = 5;

pub struct Submission {
    pub start: Instant,
    pub result: Result<String, String>,
}

pub fn run() -> Result<()> {
    println!("k8s-rolling: building {IMAGE}");
    cluster::build_image()?;
    let host_port = Ports::new()?.tcp()?;
    let kind = cluster::Kind::create(host_port)?;
    let result = kind.deploy().and_then(|()| rollout(host_port));
    if result.is_err() {
        cluster::diagnostics();
    }
    drop(kind);
    result?;
    println!("PASS: k8s-rolling");
    Ok(())
}

fn rollout(host_port: u16) -> Result<()> {
    let grace = cluster::grace_period()?;
    let old = cluster::wait_serving(host_port, REPLICAS)?;
    println!(
        "k8s-rolling: {REPLICAS} app Pods serve through NodePort {NODE_PORT} -> 127.0.0.1:{host_port}: {old:?}"
    );
    let client = Client::new(&cluster::signer()?.operator()?);
    let mut logs = diagnostics::PodLogs::start(&old)?;
    let pods = Watch::start("pod", APP_SELECTOR)?;
    let slices = Watch::start(
        "endpointslice",
        &format!("kubernetes.io/service-name={SERVICE}"),
    )?;
    let load = traffic::Traffic::start(host_port, 2, Duration::from_millis(40));
    let stop = StopOnDrop(Arc::new(AtomicBool::new(false)));
    let submitter = {
        let (client, stop) = (client.clone(), stop.0.clone());
        std::thread::spawn(move || submit_until(&client, host_port, &stop))
    };
    std::thread::sleep(WARM_UP);
    ensure!(
        !pods.snapshot().is_empty() && !slices.snapshot().is_empty(),
        "kubectl watch delivered no initial Pod or EndpointSlice objects"
    );

    let restart = Instant::now();
    support::run(cluster::kube().args(["rollout", "restart", "deployment/kxed"]))?;
    support::run(cluster::kube().args(["rollout", "status", "deployment/kxed", "--timeout=300s"]))?;
    println!(
        "k8s-rolling: rollout status complete after {:?}",
        restart.elapsed()
    );
    let deadline = Instant::now() + GONE_WINDOW;
    while !old.iter().all(|pod| watch::gone(&pods.snapshot(), pod)) {
        ensure!(
            Instant::now() < deadline,
            "old Pods were still running {GONE_WINDOW:?} after rollout status returned"
        );
        std::thread::sleep(Duration::from_millis(200));
    }
    std::thread::sleep(TAIL);
    drop(stop);
    let samples = load.finish(restart);
    let submitted = submitter.join().expect("submit thread panicked");
    let (pod_events, slice_events) = (pods.finish(), slices.finish());
    println!(
        "k8s-rolling: old Pods all exited {:?} after rollout restart",
        restart.elapsed()
    );

    let new = cluster::app_pods()?;
    ensure!(
        new.len() == REPLICAS && new.iter().all(|pod| !old.contains(pod)),
        "rollout did not replace every replica: before {old:?}, after {new:?}"
    );
    let drain_window = Duration::from_secs(DRAIN_DELAY_SECS.unsigned_abs());
    let tasks = verdict::submissions(&submitted, restart).and_then(|ids| {
        for id in &ids {
            expect_result_for(&client, host_port, id, TASK_MS, RESULT_WINDOW)?;
        }
        println!(
            "k8s-rolling: {} persistent Tasks submitted during the rollout all succeeded",
            ids.len()
        );
        Ok(())
    });
    let failures: Vec<String> = [
        verdict::pods(&pod_events, &old, DRAIN_DELAY_SECS, grace),
        cluster::killing_events(),
        verdict::endpoints(&pod_events, &slice_events, &old, drain_window),
        verdict::traffic(&samples, restart),
        tasks,
    ]
    .into_iter()
    .filter_map(|result| result.err().map(|error| format!("{error:#}")))
    .collect();
    ensure!(
        failures.is_empty(),
        "k8s-rolling verdict failed:\n{}",
        failures.join("\n")
    );
    logs.passed();
    Ok(())
}

struct StopOnDrop(Arc<AtomicBool>);

impl Drop for StopOnDrop {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Release);
    }
}

fn submit_until(client: &Client, port: u16, stop: &AtomicBool) -> Vec<Submission> {
    let mut submitted = Vec::new();
    while !stop.load(Ordering::Acquire) {
        let start = Instant::now();
        let result = submit_sleep(client, port, TASK_MS).map_err(|error| format!("{error:#}"));
        submitted.push(Submission { start, result });
        std::thread::sleep(SUBMIT_PACE);
    }
    submitted
}
