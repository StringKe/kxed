use super::cachegrind::{self, Counts};
use super::{Probe, Tree, CLIENTS, JOB_VARIABLES, QUIET_ENV};
use crate::perf_smoke::launcher::docker_args;
use anyhow::{bail, Context, Result};
use std::process::Command;

const WARMUP_MS: u64 = 500;
/// 两个窗口的 Ir 之差除以请求数之差，进程启动、预热与固定的后台任务在差值里抵消。
const WINDOWS_MS: [u64; 2] = [4_000, 12_000];
pub(super) const PROFILE_WINDOW_MS: u64 = WINDOWS_MS[1];

/// 每请求的计数；`requests` 是长短两个窗口完成数之差。
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct PerRequest {
    pub ir: f64,
    pub i1_misses: f64,
    pub requests: u64,
}

#[derive(Clone, Copy)]
pub(super) struct Run {
    pub counts: Counts,
    pub requests: u64,
}

/// 把两个窗口各跑一遍；revision 没有该模式时返回 `None`。
pub(super) fn per_request(image: &str, tree: &Tree, probe: Probe) -> Result<Option<PerRequest>> {
    let Some(short) = execute(image, tree, probe, WINDOWS_MS[0])? else {
        return Ok(None);
    };
    let Some(long) = execute(image, tree, probe, WINDOWS_MS[1])? else {
        return Ok(None);
    };
    Ok(Some(difference(short, long, probe)?))
}

pub(super) fn difference(short: Run, long: Run, probe: Probe) -> Result<PerRequest> {
    let Some(requests) = long.requests.checked_sub(short.requests).filter(|n| *n > 0) else {
        bail!(
            "{} completed no more requests in the long window than in the short one",
            probe.name()
        );
    };
    let share = |long: f64, short: f64| (long - short) / requests as f64;
    Ok(PerRequest {
        ir: share(long.counts.ir, short.counts.ir),
        i1_misses: share(long.counts.i1_misses, short.counts.i1_misses),
        requests,
    })
}

fn execute(image: &str, tree: &Tree, probe: Probe, window_ms: u64) -> Result<Option<Run>> {
    let job = job_json(probe, window_ms);
    let mut envs: Vec<(&str, &str)> = JOB_VARIABLES
        .iter()
        .map(|name| (*name, job.as_str()))
        .collect();
    envs.push((QUIET_ENV, "1"));
    let program: Vec<String> = [
        "valgrind",
        "--tool=cachegrind",
        "--cache-sim=yes",
        "--cachegrind-out-file=/dev/null",
        "/target/release/kxed-surfaces",
    ]
    .map(str::to_owned)
    .into();
    let args = docker_args(image, &tree.root, &tree.volume, true, &envs, &program);
    let mut command = Command::new("docker");
    command.args(args);
    println!("+ {} {} window={window_ms}ms", tree.label, probe.name());
    let output = command.output().context("could not run docker")?;
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    if stderr.contains("has no mode") {
        return Ok(None);
    }
    if !output.status.success() {
        bail!("{} {} failed: {stderr}", tree.label, probe.name());
    }
    let window = cachegrind::window(&stdout)?;
    if window.errors > 0 {
        bail!(
            "{} {} had {} request errors",
            tree.label,
            probe.name(),
            window.errors
        );
    }
    Ok(Some(Run {
        counts: cachegrind::summary(&stderr)?,
        requests: window.accepted,
    }))
}

pub(super) fn job_json(probe: Probe, window_ms: u64) -> String {
    serde_json::json!({
        "surface": probe.surface, "mode": probe.mode, "clients": CLIENTS, "rate": probe.rate,
        "warmup_ms": WARMUP_MS, "window_ms": window_ms, "start_ms": 0
    })
    .to_string()
}

pub(super) fn median(runs: &[PerRequest]) -> PerRequest {
    let pick = |value: fn(&PerRequest) -> f64| {
        let mut values: Vec<f64> = runs.iter().map(value).collect();
        values.sort_by(f64::total_cmp);
        values[values.len() / 2]
    };
    PerRequest {
        ir: pick(|run| run.ir),
        i1_misses: pick(|run| run.i1_misses),
        requests: runs.iter().map(|run| run.requests).sum::<u64>() / runs.len() as u64,
    }
}
