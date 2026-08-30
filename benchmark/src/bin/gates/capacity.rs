#[path = "capacity/report.rs"]
mod report;
#[path = "capacity/worker.rs"]
mod worker;

pub(super) use report::{failures, print, Measurement};
use report::{Trial, WorkerResult};

use kxed_bench::epoch_ms;
use std::collections::HashSet;
use std::process::Stdio;
use std::time::Duration;
use tokio::process::{Child, Command};

pub(super) const LEVELS: [usize; 5] = [1, 2, 4, 8, 10];
pub(super) const TRIALS: usize = 3;
pub(super) const START_DELAY_MS: u64 = 750;
pub(super) const PHASE_GAP_MS: u64 = 100;
pub(super) const TELL_MS: u64 = 700;
pub(super) const ASK_MS: u64 = 400;
pub(super) const CPU_MS: u64 = 700;
pub(super) const HTTP_MS: u64 = 700;

pub(super) fn worker_mode() -> bool {
    std::env::var("KXED_CAPACITY_WORKER").ok().as_deref() == Some("1")
}

pub(super) fn worker_main() {
    worker::main();
}

pub(super) async fn sweep() -> Result<Vec<Measurement>, String> {
    let mut measurements = Vec::with_capacity(LEVELS.len());
    for processes in LEVELS {
        let mut trials = Vec::with_capacity(TRIALS);
        for _ in 0..TRIALS {
            trials.push(run(processes).await?);
        }
        measurements.push(Measurement::from_trials(processes, &trials)?);
    }
    Ok(measurements)
}

async fn run(processes: usize) -> Result<Trial, String> {
    let executable = std::env::current_exe().map_err(|error| error.to_string())?;
    let start_ms = epoch_ms() + START_DELAY_MS;
    let mut children = Vec::with_capacity(processes);
    for _ in 0..processes {
        let child = Command::new(&executable)
            .env("KXED_CAPACITY_WORKER", "1")
            .env("KXED_CAPACITY_START_MS", start_ms.to_string())
            .env("KXED_CAPACITY_TELL_MS", TELL_MS.to_string())
            .env("KXED_CAPACITY_ASK_MS", ASK_MS.to_string())
            .env("KXED_CAPACITY_CPU_MS", CPU_MS.to_string())
            .env("KXED_CAPACITY_HTTP_MS", HTTP_MS.to_string())
            .env("KXED_CAPACITY_PHASE_GAP_MS", PHASE_GAP_MS.to_string())
            .kill_on_drop(true)
            .stdin(Stdio::null())
            .stderr(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn();
        match child {
            Ok(mut child) => match child.id() {
                Some(pid) => children.push((pid, child)),
                None => {
                    let _ = child.start_kill();
                    let _ = child.wait().await;
                    stop_children(&mut children).await;
                    return Err("capacity child has no process id".into());
                }
            },
            Err(error) => {
                stop_children(&mut children).await;
                return Err(format!("spawn N={processes} worker: {error}"));
            }
        }
    }
    collect_trial(processes, children).await
}

async fn collect_trial(processes: usize, children: Vec<(u32, Child)>) -> Result<Trial, String> {
    let mut workers = Vec::with_capacity(processes);
    let mut errors = Vec::new();
    for (pid, child) in children {
        match collect_worker(pid, child).await {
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

async fn stop_children(children: &mut [(u32, Child)]) {
    for (_, child) in children.iter_mut() {
        let _ = child.start_kill();
    }
    for (_, child) in children.iter_mut() {
        let _ = child.wait().await;
    }
}

async fn collect_worker(expected_pid: u32, child: Child) -> Result<WorkerResult, String> {
    let output = tokio::time::timeout(Duration::from_secs(8), child.wait_with_output())
        .await
        .map_err(|_| format!("worker pid={expected_pid} exceeded 8s"))?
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
    if result.pid != expected_pid {
        return Err(format!(
            "worker process id mismatch: child={expected_pid} output={}",
            result.pid
        ));
    }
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
#[path = "capacity/tests.rs"]
mod tests;
