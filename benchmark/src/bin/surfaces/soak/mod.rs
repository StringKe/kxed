//! 混合负载 soak：每台主机为 `MIX` 中每个面各起一个 worker，以固定开环速率持续施压，
//! 每个窗口报告吞吐、错误、p99、RSS、描述符与线程数，结束后停服并检查描述符与线程回到建服前。

mod judge;
mod logs;
pub(crate) mod worker;

use crate::targets;
use futures_util::future::join_all;
use judge::{End, Window};
use kxed::serde_json::json;
use kxed_bench::launch::{Launcher, HOST_ENV};
use std::process::Stdio;
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, BufReader};
use worker::{SoakJob, SOAK_ENV};

/// 各面的开环总速率（次/秒），约为 AWS N=1 容量的 1.5%；开环逐次定时的开销高于闭环，11 个面合计约占 1 vCPU 的 70%。
const MIX: &[(&str, f64)] = &[
    ("S4", 600.0),
    ("S5", 1_100.0),
    ("S6", 60.0),
    ("S7", 1_700.0),
    ("S8", 2_500.0),
    ("S9", 900.0),
    ("S10", 1_500.0),
    ("S11", 50.0),
    ("S13", 5_500.0),
    ("S16", 400.0),
    ("S17", 6_000.0),
];
const SETTLE: Duration = Duration::from_secs(15);
/// 窗口截止时每条客户端可有一个在途计划，另允许 50ms 的调度积压；持续落后会远超这个量。
const MISSED_GRACE: Duration = Duration::from_millis(50);
const SETUP: Duration = Duration::from_secs(10);
/// 同一主机上同时握手的 ssh 连接超过 sshd `MaxStartups` 会被丢弃，按面轮转主机并错开拉起。
const SPAWN_GAP: Duration = Duration::from_millis(50);

pub(crate) async fn run(launcher: &Launcher) -> Result<Vec<String>, String> {
    let hosts = integer("KXED_BENCH_SURFACES_SOAK_HOSTS", 1)? as usize;
    let seconds = integer("KXED_BENCH_SURFACES_SOAK_SECS", 7_200)?;
    let window = integer("KXED_BENCH_SURFACES_SOAK_WINDOW_SECS", 60)?;
    let windows = (seconds / window).max(4);
    let setup = SETUP + SPAWN_GAP * (hosts * MIX.len()) as u32 + launcher.startup_allowance();
    let start_ms = kxed_bench::epoch_ms() + setup.as_millis() as u64;
    let limit = setup + Duration::from_secs(windows * window) + SETTLE + Duration::from_secs(120);
    println!(
        "SOAK_CONFIG {}",
        json!({"hosts": hosts, "windows": windows, "window_secs": window, "mix": MIX, "launcher": launcher.kind()})
    );
    let executable = std::env::current_exe().map_err(|error| error.to_string())?;
    let mut workers = Vec::new();
    for &(id, rate) in MIX {
        for host in 0..hosts {
            tokio::time::sleep(SPAWN_GAP).await;
            let surface =
                targets::find(id).ok_or_else(|| format!("soak mix names unknown surface {id}"))?;
            let job = SoakJob {
                surface: id.into(),
                clients: surface.clients,
                rate,
                window_ms: window * 1_000,
                windows,
                settle_ms: SETTLE.as_millis() as u64,
                start_ms,
            };
            let encoded = kxed::serde_json::to_string(&job).map_err(|error| error.to_string())?;
            let mut child = launcher
                .launch(host, &executable)
                .env(SOAK_ENV, encoded)
                .env(HOST_ENV, launcher.host(host)?.to_string())
                .stdio(Stdio::null(), Stdio::piped(), Stdio::piped())
                .spawn()?;
            let stdout = child.stdout().ok_or("soak worker stdout was not piped")?;
            let label = format!("host{host}/{id}");
            let logs = logs::count(
                label.clone(),
                child.stderr().ok_or("soak worker stderr was not piped")?,
            );
            let missed_bound =
                surface.clients as u64 + (rate * MISSED_GRACE.as_secs_f64()).ceil() as u64;
            workers.push(async move {
                let mut windows_seen = Vec::new();
                let mut end = None;
                let mut lines = BufReader::new(stdout).lines();
                let read = async {
                    while let Ok(Some(line)) = lines.next_line().await {
                        if let Some(body) = line.strip_prefix("SOAK_WINDOW ") {
                            println!("SOAK {{\"worker\":\"{label}\",\"sample\":{body}}}");
                            match kxed::serde_json::from_str::<Window>(body) {
                                Ok(parsed) => windows_seen.push(parsed),
                                Err(error) => return Err(format!("{label} window: {error}")),
                            }
                        } else if let Some(body) = line.strip_prefix("SOAK_END ") {
                            println!("SOAK_END {{\"worker\":\"{label}\",\"end\":{body}}}");
                            end = Some(
                                kxed::serde_json::from_str::<End>(body)
                                    .map_err(|error| format!("{label} end: {error}"))?,
                            );
                        }
                    }
                    Ok::<_, String>(())
                };
                let mut failures = match tokio::time::timeout(limit, read).await {
                    Ok(Ok(())) => Vec::new(),
                    Ok(Err(error)) => vec![error],
                    Err(_) => vec![format!("{label}: exceeded {}s", limit.as_secs())],
                };
                match tokio::time::timeout(SETTLE, child.wait()).await {
                    Ok(Ok(status)) if status.success() => {}
                    Ok(Ok(status)) => failures.push(format!("{label}: exited with {status}")),
                    Ok(Err(error)) => failures.push(format!("{label}: wait {error}")),
                    Err(_) => failures.push(format!("{label}: did not exit after SOAK_END")),
                }
                match tokio::time::timeout(SETTLE, logs).await {
                    Ok(Ok((0, _))) => {}
                    Ok(Ok((flagged, first))) => failures.push(format!(
                        "{label}: {flagged} WARN or ERROR log lines, first: {}",
                        first.unwrap_or_default()
                    )),
                    Ok(Err(error)) => failures.push(format!("{label}: log reader {error}")),
                    Err(_) => failures.push(format!("{label}: stderr stayed open after exit")),
                }
                failures.extend(judge::judge(
                    &label,
                    windows as usize,
                    missed_bound,
                    &windows_seen,
                    end.as_ref(),
                ));
                failures
            });
        }
    }
    Ok(join_all(workers).await.into_iter().flatten().collect())
}

fn integer(name: &str, default: u64) -> Result<u64, String> {
    match std::env::var(name) {
        Ok(value) => value
            .parse::<u64>()
            .ok()
            .filter(|value| *value >= 1)
            .ok_or(format!("{name} must be a positive integer")),
        Err(_) => Ok(default),
    }
}
