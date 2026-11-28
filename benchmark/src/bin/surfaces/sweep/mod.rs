mod overload;

use crate::budgets;
use crate::targets::Surface;
use crate::thresholds::{self, Verdict};
use crate::worker::{Job, Sample, JOB_ENV};
use futures_util::future::try_join_all;
use kxed::serde_json::json;
use kxed_bench::baseline::{HostProfile, Metric};
use kxed_bench::histogram::Histogram;
use kxed_bench::launch::{Launcher, HOST_ENV};
use std::collections::BTreeMap;
use std::process::Stdio;
use std::time::Duration;

pub(crate) struct Settings {
    pub ns: Vec<usize>,
    pub repetitions: usize,
    pub warmup: Duration,
    pub window: Duration,
}

/// launcher 不继承父进程环境（ssh 与 docker 放置也一样），外部服务地址逐项转发。
const FORWARDED_ENV: [&str; 12] = [
    "KXED_BENCH_SURFACES_S27_BUSINESS_PAUSE_MS",
    "KXED_BENCH_SURFACES_REDIS_URL",
    "KXED_BENCH_SURFACES_SEARCH_PG_URL",
    "KXED_BENCH_SURFACES_SEARCH_MEILISEARCH_URL",
    "KXED_BENCH_SURFACES_SEARCH_MEILISEARCH_KEY",
    "KXED_BENCH_SURFACES_SEARCH_TYPESENSE_URL",
    "KXED_BENCH_SURFACES_SEARCH_TYPESENSE_KEY",
    "KXED_BENCH_SURFACES_SEARCH_CLICKHOUSE_URL",
    "KXED_BENCH_SURFACES_TASK_PG_URL",
    "KXED_BENCH_SURFACES_TASK_MYSQL_URL",
    "KXED_BENCH_SURFACES_TASK_TIDB_URL",
    "KXED_BENCH_SURFACES_TASK_VALKEY_URL",
];

struct Aggregate {
    ops_per_second: f64,
    histogram: Histogram,
    cpu_seconds: f64,
    rejected: u64,
    errors: u64,
    first_error: Option<String>,
}

pub(crate) struct Outcome {
    /// 空表示该面全部 PASS。
    pub failures: Vec<String>,
    pub metrics: Vec<Metric>,
    pub thresholds_unknown: bool,
}

pub(crate) async fn surface(
    launcher: &Launcher,
    host: &HostProfile,
    surface: &Surface,
    settings: &Settings,
) -> Result<Outcome, String> {
    let mut failures = Vec::new();
    let mut medians = Vec::new();
    let mut single_extras = Vec::new();
    for &n in &settings.ns {
        let mut rates = vec![Vec::new(); surface.modes.len()];
        for repetition in 1..=settings.repetitions {
            // 偶数轮倒序运行各模式，避免固定先后带来的温度与缓存偏差。
            let mut order: Vec<usize> = (0..surface.modes.len()).collect();
            if repetition % 2 == 0 {
                order.reverse();
            }
            for index in order {
                let mode = surface.modes[index];
                let job = job(surface, mode, surface.clients, None, settings);
                let samples = trial(launcher, n, &job).await?;
                let aggregate = aggregate(&samples);
                print_trial(surface, n, mode, repetition, &aggregate, &samples);
                if n == 1 && mode == "kxed" {
                    single_extras.extend(samples.iter().map(budget_inputs));
                }
                if aggregate.errors > 0
                    || aggregate.rejected > 0
                    || samples.iter().any(|sample| sample.accepted == 0)
                {
                    failures.push(format!(
                        "{} n={n} mode={mode} rep={repetition}: errors={} rejected={} first_error={:?}",
                        surface.id, aggregate.errors, aggregate.rejected, aggregate.first_error
                    ));
                }
                rates[index].push(aggregate.ops_per_second);
            }
        }
        for (index, mode) in surface.modes.iter().enumerate() {
            medians.push((n, *mode, median(&mut rates[index])));
        }
    }
    let baseline = medians
        .iter()
        .find(|(n, mode, _)| *n == 1 && *mode == "kxed")
        .map(|row| row.2);
    for (n, mode, value) in &medians {
        let versus_n1 = medians
            .iter()
            .find(|row| row.0 == 1 && row.1 == *mode)
            .map(|row| value / row.2);
        let versus_kxed = medians
            .iter()
            .find(|row| row.0 == *n && row.1 == "kxed")
            .map(|row| value / row.2);
        println!(
            "SURFACE_SUMMARY {}",
            json!({"surface": surface.id, "n": n, "mode": mode, "median_ops_per_second": value, "ratio_vs_n1": versus_n1, "ratio_vs_kxed": versus_kxed})
        );
    }
    let metrics = metrics(surface.id, &medians);
    let mut thresholds_unknown = false;
    for verdict in [
        thresholds::check(surface.id, &medians, host),
        budgets::check(surface.id, &single_extras, host),
    ] {
        match verdict {
            Verdict::Checked(found) => failures.extend(found),
            Verdict::Unknown(_) => thresholds_unknown = true,
        }
    }
    if let Some(capacity) = baseline {
        failures.extend(overload::overload(launcher, surface, settings, capacity).await?);
    }
    Ok(Outcome {
        failures,
        metrics,
        thresholds_unknown,
    })
}

/// 吞吐依赖硬件；对照/kxed 与 kxed 自身的 N 倍率与硬件无关。对照变快或 kxed 变慢都让比值升高，所以对照比值越低越好。
fn metrics(id: &str, medians: &[(usize, &str, f64)]) -> Vec<Metric> {
    let find = |n: usize, mode: &str| {
        medians
            .iter()
            .find(|row| row.0 == n && row.1 == mode)
            .map(|row| row.2)
    };
    let mut metrics = Vec::new();
    for &(n, mode, value) in medians {
        metrics.push(Metric::higher(format!("{id} N{n} {mode}"), "ops/s", value));
        if mode != "kxed" {
            if let Some(kxed) = find(n, "kxed") {
                metrics.push(
                    Metric::lower(format!("{id} N{n} {mode}/kxed"), "ratio", value / kxed)
                        .host_independent(),
                );
            }
        } else if n != 1 {
            if let Some(single) = find(1, "kxed") {
                metrics.push(
                    Metric::higher(format!("{id} N{n}/N1 kxed"), "ratio", value / single)
                        .host_independent(),
                );
            }
        }
    }
    metrics
}

/// 面自报的 extras 加上测量窗口内每次操作的进程 CPU；客户端与服务端同进程，CPU 两者都含。
fn budget_inputs(sample: &Sample) -> BTreeMap<String, f64> {
    let mut extras = sample.extras.clone();
    if sample.accepted > 0 {
        extras.insert(
            budgets::CPU_PER_OP.to_string(),
            sample.cpu_seconds * 1e6 / sample.accepted as f64,
        );
    }
    extras
}

fn job(
    surface: &Surface,
    mode: &str,
    clients: usize,
    rate: Option<f64>,
    settings: &Settings,
) -> Job {
    Job {
        surface: surface.id.into(),
        mode: mode.into(),
        clients,
        rate,
        warmup_ms: settings.warmup.as_millis() as u64,
        window_ms: settings.window.as_millis() as u64,
        start_ms: 0,
    }
}

async fn trial(launcher: &Launcher, n: usize, job: &Job) -> Result<Vec<Sample>, String> {
    let executable = std::env::current_exe().map_err(|error| error.to_string())?;
    let allowance = launcher.startup_allowance();
    let setup = Duration::from_secs(5);
    let job = Job {
        start_ms: kxed_bench::epoch_ms() + (setup + allowance).as_millis() as u64,
        ..job.clone()
    };
    let limit = setup
        + allowance
        + Duration::from_millis(job.warmup_ms + job.window_ms) * 2
        + Duration::from_secs(20);
    let encoded = kxed::serde_json::to_string(&job).map_err(|error| error.to_string())?;
    let mut pending = Vec::with_capacity(n);
    for index in 0..n {
        let mut launch = launcher
            .launch(index, &executable)
            .env(JOB_ENV, encoded.clone())
            .env(HOST_ENV, launcher.host(index)?.to_string());
        for name in FORWARDED_ENV {
            if let Some(url) = std::env::var_os(name) {
                launch = launch.env(name, url);
            }
        }
        let mut child = launch
            .stdio(Stdio::null(), Stdio::piped(), Stdio::piped())
            .spawn()?;
        let pid = child.id().ok_or("surface worker did not expose its pid")?;
        pending.push(async move {
            let output = tokio::time::timeout(limit, child.wait_with_output())
                .await
                .map_err(|_| format!("surface worker exceeded {}s", limit.as_secs()))?
                .map_err(|error| error.to_string())?;
            if !output.status.success() {
                return Err(format!(
                    "surface worker {pid}: {}",
                    String::from_utf8_lossy(&output.stderr)
                ));
            }
            let sample: Sample = kxed::serde_json::from_slice(&output.stdout)
                .map_err(|error| format!("surface worker {pid} output: {error}"))?;
            child.identify(sample.pid)?;
            Ok::<_, String>(sample)
        });
    }
    try_join_all(pending).await
}

fn aggregate(samples: &[Sample]) -> Aggregate {
    let histogram = Histogram::new();
    for sample in samples {
        histogram.merge(&sample.histogram);
    }
    // 聚合吞吐是各进程完成数之和除以最慢进程的耗时，与容量门禁 C 的口径一致。
    let elapsed = samples
        .iter()
        .map(|sample| sample.elapsed_seconds)
        .fold(0.0, f64::max);
    let accepted: u64 = samples.iter().map(|sample| sample.accepted).sum();
    Aggregate {
        ops_per_second: if elapsed > 0.0 {
            accepted as f64 / elapsed
        } else {
            0.0
        },
        histogram,
        cpu_seconds: samples.iter().map(|sample| sample.cpu_seconds).sum(),
        rejected: samples.iter().map(|sample| sample.rejected).sum(),
        errors: samples.iter().map(|sample| sample.errors).sum(),
        first_error: samples.iter().find_map(|sample| sample.first_error.clone()),
    }
}

fn print_trial(
    surface: &Surface,
    n: usize,
    mode: &str,
    repetition: usize,
    aggregate: &Aggregate,
    samples: &[Sample],
) {
    let workers: Vec<_> = samples
        .iter()
        .map(|sample| json!({"pid": sample.pid, "accepted": sample.accepted, "elapsed_seconds": sample.elapsed_seconds, "cpu_seconds": sample.cpu_seconds, "peak_rss_bytes": sample.peak_rss_bytes, "extras": sample.extras}))
        .collect();
    println!(
        "SURFACE {}",
        json!({
            "surface": surface.id, "n": n, "mode": mode, "repetition": repetition, "clients_per_worker": surface.clients,
            "ops_per_second": aggregate.ops_per_second, "p50_us": quantile_us(&aggregate.histogram, 0.5),
            "p99_us": quantile_us(&aggregate.histogram, 0.99), "p999_us": quantile_us(&aggregate.histogram, 0.999),
            "cpu_seconds": aggregate.cpu_seconds, "rejected": aggregate.rejected, "errors": aggregate.errors, "workers": workers,
        })
    );
}

fn quantile_us(histogram: &Histogram, quantile: f64) -> u128 {
    histogram.quantile(quantile).as_micros()
}

fn median(values: &mut [f64]) -> f64 {
    values.sort_by(f64::total_cmp);
    values.get(values.len() / 2).copied().unwrap_or(0.0)
}
