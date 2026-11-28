mod worker;

use futures_util::future::try_join_all;
use kxed::prelude::{Deserialize, Serialize};
use kxed_bench::launch::{Launcher, HOST_ENV};
use std::process::Stdio;
use std::time::Duration;

#[derive(Debug, Serialize, Deserialize)]
struct Sample {
    pid: u32,
    requests: u64,
    elapsed_seconds: f64,
    cpu_seconds: f64,
    peak_rss_bytes: u64,
}

pub(super) fn requested() -> bool {
    std::env::args().any(|arg| arg == "--http-control")
        || std::env::var_os("KXED_BENCH_GATES_HTTP_CONTROL_WORKER").is_some()
}

pub(super) fn main() {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("HTTP control runtime");
    let result = runtime.block_on(async {
        if let Ok(mode) = std::env::var("KXED_BENCH_GATES_HTTP_CONTROL_WORKER") {
            let sample = worker::run(&mode).await?;
            println!(
                "{}",
                kxed::serde_json::to_string(&sample).map_err(|error| error.to_string())?
            );
            Ok(())
        } else {
            sweep().await
        }
    });
    if let Err(error) = result {
        eprintln!("HTTP control: {error}");
        std::process::exit(1);
    }
}

async fn sweep() -> Result<(), String> {
    let launcher = Launcher::from_env()?;
    println!(
        "HTTP_CONTROL_CONFIG server_and_client=one_current_thread_runtime connections_per_worker=1,16 duration_seconds=1 warmup_ms=100 trials=3 response_bytes=2 database=ephemeral_sqlite_for_kxed launcher={} launcher_settings={} instances={}",
        launcher.kind(),
        launcher.settings(),
        launcher.instances(10)?
    );
    for n in [1, 2, 4, 8, 10] {
        for connections in [1, 16] {
            for repetition in 1..=3 {
                // 交替顺序减小固定先后造成的温度与桌面负载偏差；kxed-authz 只与同轮 kxed 对照，是 INFO，不参与门禁判定。
                let modes = if repetition % 2 == 0 {
                    ["axum", "kxed", "kxed-authz"]
                } else {
                    ["kxed-authz", "kxed", "axum"]
                };
                for mode in modes {
                    let samples = trial(&launcher, n, connections, mode).await?;
                    let requests: u64 = samples.iter().map(|row| row.requests).sum();
                    let elapsed = samples
                        .iter()
                        .map(|row| row.elapsed_seconds)
                        .fold(0.0, f64::max);
                    let cpu: f64 = samples.iter().map(|row| row.cpu_seconds).sum();
                    let rss: u64 = samples.iter().map(|row| row.peak_rss_bytes).sum();
                    println!(
                        "HTTP_CONTROL {}",
                        kxed::serde_json::json!({
                            "n": n, "mode": mode, "connections_per_worker": connections,
                            "repetition": repetition, "requests": requests,
                            "requests_per_second": requests as f64 / elapsed,
                            "elapsed_seconds": elapsed, "cpu_seconds": cpu, "peak_rss_bytes": rss,
                            "workers": samples,
                        })
                    );
                }
            }
        }
    }
    Ok(())
}

async fn trial(
    launcher: &Launcher,
    n: usize,
    connections: usize,
    mode: &str,
) -> Result<Vec<Sample>, String> {
    let executable = std::env::current_exe().map_err(|error| error.to_string())?;
    let allowance = launcher.startup_allowance();
    let start = kxed_bench::epoch_ms() + 1000 + allowance.as_millis() as u64;
    let limit = Duration::from_secs(10) + allowance;
    let mut pending = Vec::new();
    for index in 0..n {
        let mut child = launcher
            .launch(index, &executable)
            .env("KXED_BENCH_GATES_HTTP_CONTROL_WORKER", mode)
            .env(
                "KXED_BENCH_GATES_HTTP_CONTROL_CONNECTIONS",
                connections.to_string(),
            )
            .env("KXED_BENCH_GATES_HTTP_CONTROL_START", start.to_string())
            .env(HOST_ENV, launcher.host(index)?.to_string())
            .stdio(Stdio::null(), Stdio::piped(), Stdio::piped())
            .spawn()?;
        let pid = child.id().ok_or("HTTP worker did not expose its pid")?;
        pending.push(async move {
            let output = tokio::time::timeout(limit, child.wait_with_output())
                .await
                .map_err(|_| format!("HTTP worker exceeded {}s", limit.as_secs()))?
                .map_err(|error| error.to_string())?;
            if !output.status.success() {
                return Err(format!(
                    "HTTP worker {pid}: {}",
                    String::from_utf8_lossy(&output.stderr)
                ));
            }
            let sample: Sample =
                kxed::serde_json::from_slice(&output.stdout).map_err(|error| error.to_string())?;
            if child.identify(sample.pid).is_err()
                || sample.requests == 0
                || !sample.elapsed_seconds.is_finite()
                || sample.elapsed_seconds < 1.0
            {
                return Err("invalid HTTP worker measurement".into());
            }
            Ok(sample)
        });
    }
    try_join_all(pending).await
}
