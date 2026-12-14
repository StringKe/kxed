//! C5 慢盘：full-backend 的 Task 存储放在本轮专用的 loop ext4 卷上，周期 `fsfreeze` 让写入阻塞。
//! 存储是本机 SQLite 文件，或数据源专用容器的数据目录；判据与覆盖范围见 `docs/maintainers/RELIABILITY.md` 的 C5。

mod disk;
mod livecell;
mod probe;
mod server;
mod verdict;
mod volume;

use crate::mixed_cluster::probes::tasks_succeeded;
use crate::rooms_cluster::client::Client;
use crate::rooms_cluster::spawn::Cluster;
use crate::rooms_cluster::window::wait_converged;
use crate::rooms_cluster::{session_key, shutdown};
use crate::support::evidence::Evidence;
use crate::support::idempotent::{self, Keys, Tally};
use crate::support::{self, jwt::Signer};
use crate::task_cluster_smoke::spawn::build_example;
use anyhow::{bail, Result};
use disk::Disk;
use probe::Outcomes;
use std::path::Path;
use std::process::Command;
use std::time::{Duration, Instant};

const ADMISSION_TIMEOUT: &str = "1s";
/// admission 期限 1s 加 HTTP 与调度余量。
const SUBMIT_BOUND: Duration = Duration::from_secs(3);
/// 每次冻结至少持续这么久，长于 admission 期限与 3s 的 Task 租期。
const FROZEN_AT_LEAST: Duration = Duration::from_secs(4);
const ROUNDS: usize = 2;
const CYCLES: usize = 3;
const SLEEP_MS: u64 = 50;

pub fn run(names: &[String]) -> Result<()> {
    match std::env::var("KXED_SLOW_DISK_SCENARIO").as_deref() {
        Ok("livecell") if names.is_empty() => livecell::run(),
        Ok("livecell") => bail!("the livecell slow-disk scenario takes no backend names"),
        Ok("task") | Err(std::env::VarError::NotPresent) => {
            evidence_for(names)?.print("slow-disk");
            Ok(())
        }
        _ => bail!("KXED_SLOW_DISK_SCENARIO must be task or livecell"),
    }
}

pub fn evidence() -> Result<Evidence> {
    evidence_for(&[])
}

/// 不带参数时依次跑全部后端；缺运行条件的后端记 UNKNOWN，其余照跑。
fn evidence_for(names: &[String]) -> Result<Evidence> {
    let all: Vec<&str> = std::iter::once("sqlite").chain(server::NAMES).collect();
    if let Some(name) = names.iter().find(|name| !all.contains(&name.as_str())) {
        bail!(
            "unknown slow-disk backend {name}; expected one of {}",
            all.join(", ")
        );
    }
    let mut missing = Vec::new();
    let mut binary = None;
    for name in all {
        if !names.is_empty() && !names.iter().any(|selected| selected == name) {
            continue;
        }
        let absent = match name {
            "sqlite" => missing_condition(),
            _ => missing_docker(),
        };
        if let Some(reason) = absent {
            missing.push(format!("{name}: {reason}"));
            continue;
        }
        let binary = match &binary {
            Some(binary) => binary,
            None => binary.insert(build_example()?),
        };
        for count in [1, 3] {
            run_cluster(binary, name, count)?;
        }
        println!("PASS: slow-disk {name}");
    }
    Ok(match missing.is_empty() {
        true => Evidence::Pass,
        false => Evidence::Unknown(missing.join("; ")),
    })
}

fn missing_docker() -> Option<String> {
    let ok = Command::new("docker")
        .args(["version", "--format", "{{.Server.Version}}"])
        .output()
        .is_ok_and(|output| output.status.success());
    (!ok).then(|| "needs a docker daemon that allows --privileged containers".to_owned())
}

fn missing_condition() -> Option<String> {
    if !cfg!(target_os = "linux") {
        return Some("needs a Linux host: fsfreeze on a loop-mounted ext4".to_owned());
    }
    if !support::privileged::available() {
        return Some("needs root or passwordless sudo for the loop mount and fsfreeze".to_owned());
    }
    let paths: Vec<_> = std::env::var_os("PATH")
        .map(|value| std::env::split_paths(&value).collect())
        .unwrap_or_default();
    ["mkfs.ext4", "mount", "mountpoint", "fsfreeze", "umount"]
        .into_iter()
        .find(|tool| !paths.iter().any(|dir| dir.join(tool).is_file()))
        .map(|tool| format!("needs {tool} on PATH"))
}

/// 卷先于进程创建、后于进程释放：卸载时库文件已经没有进程打开。
fn run_cluster(binary: &Path, name: &str, count: usize) -> Result<()> {
    let volume = Disk::create(name)?;
    let logs = tempfile::Builder::new()
        .prefix("kxed-slow-disk-logs-")
        .tempdir()?;
    let (signer, key) = Signer::random()?;
    let storage = volume.storage_url();
    let env = vec![
        ("KXED__AUTH__JWT__SECRET".to_owned(), key),
        (
            "KXED__SESSION__COOKIE__PROTECTION__KEY".to_owned(),
            session_key()?,
        ),
        ("KXED__TASKS__STORAGE__URL".to_owned(), storage),
        (
            "KXED__TASKS__ADMISSION_TIMEOUT".to_owned(),
            ADMISSION_TIMEOUT.to_owned(),
        ),
    ];
    let client = Client::new(&signer.operator()?);
    let mut cluster = Cluster::start(binary, logs.path(), count, env)?;
    let result = scenario(&client, &mut cluster, &volume).and_then(|()| shutdown(&mut cluster));
    if let Err(error) = result {
        cluster.cleanup();
        for log in cluster.logs() {
            eprintln!(
                "=== {} ===\n{}",
                log.display(),
                support::failure_log_tail(&log)
            );
        }
        if let Some(server) = volume.server_log() {
            eprintln!("=== {name} server ===\n{server}");
        }
        return Err(error.context(format!("C5 slow-disk {name} N={count}")));
    }
    Ok(())
}

fn scenario(client: &Client, cluster: &mut Cluster, volume: &Disk) -> Result<()> {
    let count = cluster.nodes.len();
    let recovery = volume.recovery();
    let keys = Keys::new("slow-disk")?;
    let path = format!("/tasks/sleep?ms={SLEEP_MS}");
    wait_converged(client, cluster, count)?;
    let baseline = submit_on_each(client, cluster, &keys, &path, recovery)?;
    tasks_succeeded(client, cluster, &baseline)?;
    for cycle in 0..CYCLES {
        let mut outcomes = Outcomes::default();
        let freeze = volume.freeze()?;
        let frozen_at = Instant::now();
        for _ in 0..ROUNDS {
            probe::frozen_round(client, cluster, &keys, &path, SUBMIT_BOUND, &mut outcomes)?;
        }
        ensure_alive(cluster)?;
        std::thread::sleep(FROZEN_AT_LEAST.saturating_sub(frozen_at.elapsed()));
        let frozen_for = frozen_at.elapsed();
        freeze.thaw()?;
        let thawed = Instant::now();
        let mut accepted = submit_on_each(client, cluster, &keys, &path, recovery)?;
        let recovered = thawed.elapsed();
        let tally = settle(client, cluster, &outcomes, &mut accepted, recovery)?;
        ensure_alive(cluster)?;
        println!(
            "C5 N={count} cycle={cycle} frozen={}ms rejected={} {tally} recovered={}ms tasks={}",
            frozen_for.as_millis(),
            outcomes.rejected.len(),
            recovered.as_millis(),
            accepted.len()
        );
    }
    wait_converged(client, cluster, count)
}

/// 解冻后不重启：每个进程用一个键提交直到 200，期间的 503 与 504 都按原键重试。
fn submit_on_each(
    client: &Client,
    cluster: &Cluster,
    keys: &Keys,
    path: &str,
    recovery: Duration,
) -> Result<Vec<String>> {
    cluster
        .nodes
        .iter()
        .map(|node| {
            idempotent::resubmit(&keys.next(), path, recovery, |path, key| {
                client.post_keyed(node.http, path, key)
            })
        })
        .collect()
}

/// 504 按原键原样重提，候选 id 要么就是重提结果、要么查不到；503 的键换内容重提必须被接纳，返回 409 说明调用方放弃的积压写入在解冻后仍然落盘。
fn settle(
    client: &Client,
    cluster: &Cluster,
    outcomes: &Outcomes,
    accepted: &mut Vec<String>,
    recovery: Duration,
) -> Result<Tally> {
    let port = cluster.nodes[0].http;
    let post = |path: &str, key: &str| client.post_keyed(port, path, key);
    let mut resubmitted = Vec::new();
    for entry in &outcomes.unconfirmed {
        resubmitted.push(idempotent::resubmit(
            &entry.key,
            &entry.path,
            recovery,
            post,
        )?);
    }
    let changed = format!("/tasks/sleep?ms={}", SLEEP_MS + 1);
    for key in &outcomes.rejected {
        accepted.push(idempotent::resubmit(key, &changed, recovery, post)?);
    }
    accepted.extend(resubmitted.iter().cloned());
    tasks_succeeded(client, cluster, accepted)?;
    let mut tally = Tally::default();
    for (entry, id) in outcomes.unconfirmed.iter().zip(&resubmitted) {
        let settled = idempotent::resolve(&entry.candidate, id, recovery, |candidate| {
            client.lookup(port, candidate)
        })?;
        tally.record(settled);
    }
    Ok(tally)
}

fn ensure_alive(cluster: &mut Cluster) -> Result<()> {
    for node in &mut cluster.nodes {
        let index = node.index;
        if let Some(child) = node.child() {
            if let Some(status) = child.try_wait()? {
                bail!("node {index} exited with {status}");
            }
        }
    }
    Ok(())
}
