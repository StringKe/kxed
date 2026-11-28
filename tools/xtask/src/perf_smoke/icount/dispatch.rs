//! `#[dispatch]` 本机调用的探针：`kxed-dispatch-orchestrator --worker` 在 cachegrind 下经 stdin 收命令，短长两批 `Run` 的 Ir 之差除以调用数之差，worker 启动与关停的成本相减抵消。

use super::cachegrind;
use super::measure::{difference, PerRequest, Run};
use super::{Probe, Tree};
use crate::perf_smoke::launcher::docker_args;
use anyhow::{bail, Context, Result};
use std::process::Command;

const BINARY: &str = "/target/release/kxed-dispatch-orchestrator";
/// worker 单次 `Run` 的调用数上限是 16,384，锚点检出也是这个值。
const CALLS_PER_RUN: u64 = 16_000;
const BATCHES: [u64; 2] = [2, 8];
const WINDOW: u64 = 64;
/// 命令经环境变量交给容器里的 `sh`，由它灌进 valgrind 下的 worker。
const COMMANDS_VARIABLE: &str = "KXED_ICOUNT_DISPATCH_COMMANDS";
/// 基线与 HEAD revision 的 worker 读不同前缀的环境变量，两套都设。
const WORKER_PREFIXES: [&str; 2] = ["KXED_BENCH_DISPATCH", "KXED_DISPATCH"];
/// worker 把 Fabric 与 HTTP 绑到这个地址，容器里只有回环。
const HOST_VARIABLE: &str = "KXED_BENCH_HOST";

pub(super) fn per_call(image: &str, tree: &Tree, probe: Probe) -> Result<Option<PerRequest>> {
    let short = execute(image, tree, probe, BATCHES[0])?;
    let long = execute(image, tree, probe, BATCHES[1])?;
    Ok(Some(difference(short, long, probe)?))
}

/// 对照探针（`tokio`）只做同样的任务调度与计数，不经 `#[dispatch]`。
fn worker_mode(probe: Probe) -> &'static str {
    if probe.mode == "tokio" {
        "tokio"
    } else {
        "dispatch"
    }
}

pub(super) fn commands(mode: &str, batches: u64) -> String {
    let run = |batch: u64| {
        serde_json::json!({"Run": {
            "mode": mode, "compute": false, "first": batch * CALLS_PER_RUN,
            "count": CALLS_PER_RUN, "window": WINDOW
        }})
        .to_string()
    };
    let mut lines = vec!["\"Reset\"".to_owned()];
    lines.extend((0..batches).map(run));
    lines.push("\"Stop\"".to_owned());
    lines.join("\n")
}

fn execute(image: &str, tree: &Tree, probe: Probe, batches: u64) -> Result<Run> {
    let commands = commands(worker_mode(probe), batches);
    let script = format!(
        "printf '%s\\n' \"${COMMANDS_VARIABLE}\" | valgrind --tool=cachegrind --cache-sim=yes --cachegrind-out-file=/dev/null {BINARY} --worker 1"
    );
    let mut envs = vec![
        (COMMANDS_VARIABLE.to_owned(), commands.as_str()),
        (HOST_VARIABLE.to_owned(), "127.0.0.1"),
        ("KXED_BENCH_DISPATCH_QUIET_BACKGROUND".to_owned(), "1"),
    ];
    let settings = [
        ("N", "1"),
        ("INDEX", "0"),
        ("NAMESPACE", "icount"),
        ("GOSSIP", "127.0.0.1:47931"),
        ("SEED", ""),
    ];
    for prefix in WORKER_PREFIXES {
        envs.extend(
            settings
                .iter()
                .map(|(name, value)| (format!("{prefix}_{name}"), *value)),
        );
    }
    let envs: Vec<(&str, &str)> = envs
        .iter()
        .map(|(name, value)| (name.as_str(), *value))
        .collect();
    let program: Vec<String> = ["sh", "-c", script.as_str()].map(str::to_owned).into();
    let args = docker_args(image, &tree.root, &tree.volume, true, &envs, &program);
    println!("+ {} {} batches={batches}", tree.label, probe.name());
    let output = Command::new("docker")
        .args(args)
        .output()
        .context("could not run docker")?;
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    if !output.status.success() {
        bail!("{} {} failed: {stderr}", tree.label, probe.name());
    }
    let measured = stdout.matches("\"Measured\"").count() as u64;
    if measured != batches || !stdout.contains("\"Stopped\"") {
        bail!(
            "{} {} answered {measured} of {batches} runs or never stopped: {stderr}",
            tree.label,
            probe.name()
        );
    }
    Ok(Run {
        counts: cachegrind::summary(&stderr)?,
        requests: batches * CALLS_PER_RUN,
    })
}
