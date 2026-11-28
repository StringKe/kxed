mod report;
mod worker;

pub(super) use report::{failures, metrics, print, Measurement};
use report::{Trial, WorkerResult};

use kxed_bench::baseline::HostProfile;
use kxed_bench::epoch_ms;
use kxed_bench::launch::{Instance, Launcher, HOST_ENV};
use std::collections::HashSet;
use std::process::Stdio;
use std::time::Duration;

pub(super) const LEVELS: [usize; 5] = [1, 2, 4, 8, 10];
pub(super) const TRIALS: usize = 3;
pub(super) const START_DELAY_MS: u64 = 750;
pub(super) const PHASE_GAP_MS: u64 = 100;
pub(super) const TELL_MS: u64 = 700;
pub(super) const ASK_MS: u64 = 400;
pub(super) const CPU_MS: u64 = 700;
pub(super) const HTTP_MS: u64 = 700;

pub(super) fn worker_mode() -> bool {
    std::env::var("KXED_BENCH_GATES_CAPACITY_WORKER")
        .ok()
        .as_deref()
        == Some("1")
}

pub(super) fn worker_main() {
    worker::main();
}

pub(super) async fn sweep() -> Result<(Vec<Measurement>, HostProfile), String> {
    let launcher = Launcher::from_env()?;
    let profile = launcher.host_profile();
    let largest = LEVELS.iter().copied().max().unwrap_or(1);
    println!(
        "CAPACITY_CONFIG {}",
        kxed::serde_json::json!({
            "levels": LEVELS, "trials": TRIALS, "launcher": launcher.kind(),
            "launcher_settings": launcher.settings(), "instances": launcher.instances(largest)?,
            "start_delay_ms": START_DELAY_MS + allowance_ms(&launcher),
        })
    );
    let mut measurements = Vec::with_capacity(LEVELS.len());
    for processes in LEVELS {
        let mut trials = Vec::with_capacity(TRIALS);
        for _ in 0..TRIALS {
            trials.push(run(&launcher, processes).await?);
        }
        measurements.push(Measurement::from_trials(processes, &trials)?);
    }
    Ok((measurements, profile))
}

/// 容器启动耗时只推迟共同起跑时刻与回收期限，测量窗口本身不变。
fn allowance_ms(launcher: &Launcher) -> u64 {
    launcher.startup_allowance().as_millis() as u64
}

async fn run(launcher: &Launcher, processes: usize) -> Result<Trial, String> {
    let executable = std::env::current_exe().map_err(|error| error.to_string())?;
    let start_ms = epoch_ms() + START_DELAY_MS + allowance_ms(launcher);
    let mut children = Vec::with_capacity(processes);
    for index in 0..processes {
        let child = launcher
            .launch(index, &executable)
            .inherit_env()
            .env("KXED_BENCH_GATES_CAPACITY_WORKER", "1")
            .env("KXED_BENCH_GATES_CAPACITY_START_MS", start_ms.to_string())
            .env("KXED_BENCH_GATES_CAPACITY_TELL_MS", TELL_MS.to_string())
            .env("KXED_BENCH_GATES_CAPACITY_ASK_MS", ASK_MS.to_string())
            .env("KXED_BENCH_GATES_CAPACITY_CPU_MS", CPU_MS.to_string())
            .env("KXED_BENCH_GATES_CAPACITY_HTTP_MS", HTTP_MS.to_string())
            .env(
                "KXED_BENCH_GATES_CAPACITY_PHASE_GAP_MS",
                PHASE_GAP_MS.to_string(),
            )
            .env(HOST_ENV, launcher.host(index)?.to_string())
            .stdio(Stdio::null(), Stdio::piped(), Stdio::piped())
            .spawn();
        match child {
            Ok(child) => children.push(child),
            Err(error) => {
                stop_children(&mut children).await;
                return Err(format!("spawn N={processes} worker: {error}"));
            }
        }
    }
    collect_trial(launcher, processes, children).await
}

async fn collect_trial(
    launcher: &Launcher,
    processes: usize,
    children: Vec<Instance>,
) -> Result<Trial, String> {
    let limit = Duration::from_secs(8) + launcher.startup_allowance();
    let mut workers = Vec::with_capacity(processes);
    let mut errors = Vec::new();
    for child in children {
        match collect_worker(child, limit).await {
            Ok(worker) => workers.push(worker),
            Err(error) => errors.push(error),
        }
    }
    if !errors.is_empty() {
        return Err(format!("N={processes}: {}", errors.join("; ")));
    }
    let unique_pids: HashSet<_> = workers.iter().map(|worker| worker.pid).collect();
    if unique_pids.len() != processes {
        return Err(format!(
            "N={processes}: expected {processes} distinct OS process ids, got {}",
            unique_pids.len()
        ));
    }
    Ok(Trial { workers })
}

async fn stop_children(children: &mut [Instance]) {
    for child in children.iter_mut() {
        let _ = child.start_kill();
    }
    for child in children.iter_mut() {
        let _ = child.wait().await;
    }
}

async fn collect_worker(mut child: Instance, limit: Duration) -> Result<WorkerResult, String> {
    let expected_pid = child.id().ok_or("capacity child has no process id")?;
    let output = tokio::time::timeout(limit, child.wait_with_output())
        .await
        .map_err(|_| format!("worker pid={expected_pid} exceeded {}s", limit.as_secs()))?
        .map_err(|error| error.to_string())?;
    if !output.status.success() {
        return Err(format!(
            "worker pid={expected_pid} exit={} stderr={}",
            output.status,
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    let stdout = String::from_utf8(output.stdout).map_err(|error| error.to_string())?;
    let mut fields = stdout.split_whitespace();
    if fields.next() != Some("CAPACITY") {
        return Err(format!("worker pid={expected_pid} missing CAPACITY tag"));
    }
    let result = WorkerResult {
        pid: parse_field(fields.next(), "pid")?,
        tell: parse_field(fields.next(), "tell")?,
        ask: parse_field(fields.next(), "ask")?,
        cpu: parse_field(fields.next(), "cpu")?,
        http: parse_field(fields.next(), "http")?,
    };
    if fields.next().is_some() {
        return Err(format!(
            "worker pid={expected_pid} emitted unexpected output"
        ));
    }
    child
        .identify(result.pid)
        .map_err(|error| format!("worker process id mismatch: {error}"))?;
    Ok(result)
}

fn parse_field<T>(field: Option<&str>, name: &str) -> Result<T, String>
where
    T: std::str::FromStr,
    T::Err: std::fmt::Display,
{
    field
        .ok_or_else(|| format!("worker missing {name}"))?
        .parse()
        .map_err(|error| format!("invalid worker {name}: {error}"))
}

#[cfg(test)]
mod tests;
