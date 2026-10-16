//! 性能面测量：每个面在 N 个独立进程里各自运行服务端与客户端，报告聚合吞吐、p50/p99/p999、外部对照倍率与 2 倍过载行为。
//! 用法 `kxed-surfaces <S编号>...`、`kxed-surfaces all`、`kxed-surfaces soak` 或 `--list`；`KXED_BENCH_SURFACES_N`、`KXED_BENCH_SURFACES_SECS`、`KXED_BENCH_SURFACES_REPS` 覆盖档位、窗口与重复次数。

mod budgets;
mod cost;
mod load;
mod soak;
mod sweep;
mod targets;
mod thresholds;
mod worker;

use kxed_bench::baseline::{self, Report};
use kxed_bench::launch::Launcher;
use std::time::{Duration, Instant};

const COST_SURFACE: &str = "S20";
const SOAK_SURFACE: &str = "S21";

fn main() {
    let entered = Instant::now();
    kxed_bench::require_release_build();
    kxed_bench::init_app_logging();
    let runtime = match tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
    {
        Ok(runtime) => runtime,
        Err(error) => {
            eprintln!("kxed-surfaces runtime: {error}");
            std::process::exit(2);
        }
    };
    if let Ok(encoded) = std::env::var(worker::JOB_ENV) {
        let result =
            kxed::serde_json::from_str::<worker::Job>(&encoded).map_err(|error| error.to_string());
        match result.and_then(|job| runtime.block_on(worker::run(job))) {
            Ok(sample) => println!(
                "{}",
                kxed::serde_json::to_string(&sample).unwrap_or_default()
            ),
            Err(error) => {
                eprintln!("{error}");
                std::process::exit(1);
            }
        }
        return;
    }
    if let Ok(encoded) = std::env::var(soak::worker::SOAK_ENV) {
        let result = kxed::serde_json::from_str::<soak::worker::SoakJob>(&encoded)
            .map_err(|error| error.to_string());
        if let Err(error) = result.and_then(|job| runtime.block_on(soak::worker::run(job))) {
            eprintln!("{error}");
            std::process::exit(1);
        }
        return;
    }
    if let Ok(mode) = std::env::var(cost::serve::SERVE_ENV) {
        if let Err(error) = runtime.block_on(cost::serve::serve(&mode, entered)) {
            eprintln!("{error}");
            std::process::exit(1);
        }
        return;
    }
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.is_empty() || args.iter().any(|arg| arg == "--list") {
        for surface in targets::ALL {
            println!(
                "{} {} modes={}",
                surface.id,
                surface.name,
                surface.modes.join(",")
            );
        }
        println!("{COST_SURFACE} startup, idle and per-connection cost modes=kxed,axum");
        println!("{SOAK_SURFACE} mixed-load soak (argument `soak`) modes=kxed");
        return;
    }
    if args.iter().any(|arg| arg == "soak") {
        let result = runtime.block_on(async { soak::run(&Launcher::from_env()?).await });
        match result {
            Ok(failures) if failures.is_empty() => println!("SURFACES PASS"),
            Ok(failures) => {
                for failure in &failures {
                    println!("SURFACE_FAIL {SOAK_SURFACE} {failure}");
                }
                std::process::exit(1);
            }
            Err(error) => {
                eprintln!("kxed-surfaces soak: {error}");
                std::process::exit(2);
            }
        }
        return;
    }
    let all = args.iter().any(|arg| arg == "all");
    let with_cost = all
        || args
            .iter()
            .any(|arg| arg.eq_ignore_ascii_case(COST_SURFACE));
    let selected: Vec<&targets::Surface> = if all {
        targets::ALL.iter().collect()
    } else {
        match args
            .iter()
            .filter(|arg| !arg.eq_ignore_ascii_case(COST_SURFACE))
            .map(|arg| targets::find(arg).ok_or(arg))
            .collect()
        {
            Ok(selected) => selected,
            Err(arg) => {
                eprintln!("unknown surface {arg}; see --list");
                std::process::exit(2);
            }
        }
    };
    let settings = match settings() {
        Ok(settings) => settings,
        Err(error) => {
            eprintln!("{error}");
            std::process::exit(2);
        }
    };
    let failed = runtime.block_on(async {
        let launcher = Launcher::from_env()?;
        println!(
            "SURFACES_CONFIG ns={:?} repetitions={} warmup_ms={} window_ms={} launcher={} launcher_settings={}",
            settings.ns,
            settings.repetitions,
            settings.warmup.as_millis(),
            settings.window.as_millis(),
            launcher.kind(),
            launcher.settings()
        );
        let host = launcher.host_profile();
        let measured = host.measured();
        println!(
            "SURFACES_HOST {}",
            kxed::serde_json::json!({"os": measured.os, "arch": measured.arch, "cpus": measured.cpus, "product": measured.product, "launcher": host.launcher})
        );
        let mut failed = false;
        let mut metrics = Vec::new();
        let mut thresholds_unknown = false;
        for surface in selected {
            match sweep::surface(&launcher, &host, surface, &settings).await {
                Ok(outcome) => {
                    for failure in &outcome.failures {
                        println!("SURFACE_FAIL {failure}");
                    }
                    failed |= !outcome.failures.is_empty();
                    metrics.extend(outcome.metrics);
                    thresholds_unknown |= outcome.thresholds_unknown;
                }
                Err(error) => {
                    println!("SURFACE_FAIL {} setup: {error}", surface.id);
                    failed = true;
                }
            }
        }
        if thresholds_unknown {
            println!("SURFACES THRESHOLDS UNKNOWN");
        }
        // local 与 ssh 放置的比值不可互比，launcher 种类进入 scope。
        let report = Report::new("kxed-surfaces", host, metrics).scope("launcher", launcher.kind());
        for failure in baseline::finish(&report)? {
            println!("SURFACE_FAIL baseline {failure}");
            failed = true;
        }
        if with_cost {
            if launcher.kind() != "local" {
                return Err(format!("{COST_SURFACE} measures child processes on this host and needs KXED_BENCH_LAUNCHER=local"));
            }
            let failures = cost::run().await?;
            for failure in &failures {
                println!("SURFACE_FAIL {failure}");
            }
            failed |= !failures.is_empty();
        }
        Ok::<_, String>(failed)
    });
    match failed {
        Ok(false) => println!("SURFACES PASS"),
        Ok(true) => std::process::exit(1),
        Err(error) => {
            eprintln!("kxed-surfaces: {error}");
            std::process::exit(2);
        }
    }
}

fn settings() -> Result<sweep::Settings, String> {
    let ns = match std::env::var("KXED_BENCH_SURFACES_N") {
        Ok(value) => value
            .split(',')
            .map(|n| {
                n.trim()
                    .parse::<usize>()
                    .ok()
                    .filter(|n| (1..=32).contains(n))
            })
            .collect::<Option<Vec<_>>>()
            .filter(|ns| ns.contains(&1))
            .ok_or("KXED_BENCH_SURFACES_N must be a comma list of 1..=32 that includes 1")?,
        Err(_) => vec![1, 10],
    };
    let integer = |name: &str, default: u64, minimum: u64| match std::env::var(name) {
        Ok(value) => value
            .parse::<u64>()
            .ok()
            .filter(|value| *value >= minimum)
            .ok_or(format!("{name} must be an integer of at least {minimum}")),
        Err(_) => Ok(default),
    };
    Ok(sweep::Settings {
        ns,
        repetitions: integer("KXED_BENCH_SURFACES_REPS", 3, 1)? as usize,
        warmup: Duration::from_millis(300),
        window: Duration::from_secs(integer("KXED_BENCH_SURFACES_SECS", 3, 1)?),
    })
}
