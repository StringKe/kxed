mod capacity;
mod channel_control;
mod framework;
mod host;
mod http_control;
mod network_control;

use kxed_bench::baseline::{self, HostProfile, Metric, Report};
use kxed_bench::{b1_local_tell, b2_local_ask, b3_tcp_tell, b4_busy, b4b_ok};

const B4_BUSY_LIMIT_US: f64 = 1_000.0;

fn main() {
    kxed_bench::require_release_build();
    if channel_control::requested() {
        channel_control::main();
    } else if http_control::requested() {
        http_control::main();
    } else if network_control::requested() {
        network_control::main();
    } else if capacity::worker_mode() {
        capacity::worker_main();
    } else {
        gates_main();
    }
}

fn gates_main() {
    kxed_bench::init_app_logging();
    let runtime = match tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
    {
        Ok(runtime) => runtime,
        Err(error) => {
            eprintln!("kxed-gates runtime: {error}");
            std::process::exit(2);
        }
    };
    let capacity = !std::env::args().any(|arg| arg == "--single-process");
    let failures = runtime.block_on(run_gates(capacity));
    if failures.rate.is_empty() && failures.contract.is_empty() {
        println!("GATES PASS");
    } else {
        for failure in &failures.rate {
            println!("FAIL_RATE {failure}");
        }
        for failure in &failures.contract {
            println!("FAIL_CONTRACT {failure}");
        }
        std::process::exit(1);
    }
}

/// perf-smoke 只对 `rate`（吞吐与时延的数值门槛）按多数表决；`contract`（结果、计数、顺序与准入不对）一次即失败。
#[derive(Default)]
pub(crate) struct Failures {
    pub rate: Vec<String>,
    pub contract: Vec<String>,
}

impl Failures {
    pub fn extend(&mut self, other: Failures) {
        self.rate.extend(other.rate);
        self.contract.extend(other.contract);
    }
}

#[derive(Default)]
struct Run {
    failures: Failures,
    metrics: Vec<Metric>,
    /// 容量档位由 launcher 放置；为 None 时全部指标都在本机测得。
    host: Option<HostProfile>,
}

/// 固定下限之外再与上次被接受的记录比较；基线失败并入 failures，`GATES PASS` 仍是唯一成功标记。
async fn run_gates(capacity: bool) -> Failures {
    let mut run = Run::default();
    single_process(&mut run).await;
    if capacity {
        // 容量 sweep 不进 perf-smoke 的表决，失败一律按合同失败报告。
        match capacity::sweep().await {
            Ok((measurements, profile)) => {
                capacity::print(&measurements);
                run.failures
                    .contract
                    .extend(capacity::failures(&measurements));
                run.metrics.extend(capacity::metrics(&measurements));
                run.host = Some(profile);
            }
            Err(error) => run
                .failures
                .contract
                .push(format!("capacity measurement failed: {error}")),
        }
    }
    let host = run.host.unwrap_or_else(HostProfile::local);
    let report = Report::new("kxed-gates", host, run.metrics).scope("capacity", capacity);
    match baseline::finish(&report) {
        Ok(regressions) => run.failures.rate.extend(regressions),
        Err(error) => run.failures.contract.push(format!("baseline: {error}")),
    }
    run.failures
}

async fn single_process(run: &mut Run) {
    let failures = &mut run.failures;
    let reference = host::measure().await;
    host::print(&reference);
    run.metrics.push(host::metric(&reference));

    let b1 = b1_local_tell().await;
    println!("B1 {b1:.3e} tell/s");
    run.metrics.push(Metric::higher("B1", "tell/s", b1));
    if !b1.is_finite() || b1 < 1_000_000.0 {
        failures.rate.push(format!("B1 {b1:.3e} < 1e6 tell/s"));
    }

    let b2 = b2_local_ask().await;
    println!("B2 {b2:.3e} ask/s");
    run.metrics.push(Metric::higher("B2", "ask/s", b2));
    if !b2.is_finite() || b2 <= 0.0 {
        failures
            .contract
            .push("B2 did not complete a local oneshot ask".into());
    }

    let b3 = b3_tcp_tell().await;
    println!("B3 {b3:.3e} tell/s");
    run.metrics.push(Metric::higher("B3", "tell/s", b3));
    if !b3.is_finite() || b3 < 100_000.0 {
        failures.rate.push(format!("B3 {b3:.3e} < 1e5 tell/s"));
    }

    let b4 = b4_busy().await;
    println!(
        "B4 observed={} accepted={} latency={:.1}us",
        b4.observed, b4.accepted, b4.latency_us
    );
    // 单次 Busy 返回只有微秒级，噪声大于任何可判定的回退幅度。
    run.metrics
        .push(Metric::info("B4 latency", "us", b4.latency_us));
    let app_credit =
        kxed_runtime::fabric::INITIAL_CREDIT - kxed_runtime::fabric::PROBE_CREDIT_RESERVE;
    if !b4.observed || b4.accepted != u64::from(app_credit) {
        failures
            .contract
            .push(format!("B4 did not exhaust exactly {app_credit} credits"));
    }
    if !b4.latency_us.is_finite() || b4.latency_us > B4_BUSY_LIMIT_US {
        failures
            .rate
            .push(format!("B4 Busy took {:.1}us", b4.latency_us));
    }

    let b4b = b4b_ok().await;
    println!("B4b {b4b}");
    if !b4b {
        failures
            .contract
            .push("B4b bilateral asks did not complete through the reply lane".into());
    }

    match framework::run().await {
        Ok(measurement) => {
            framework::print(&measurement);
            failures.extend(framework::failures(&measurement));
            run.metrics.extend(framework::metrics(&measurement));
        }
        Err(error) => failures
            .contract
            .push(format!("framework measurement failed: {error}")),
    }
}
