mod capacity;
mod channel_control;
mod framework;
mod host;
mod http_control;
mod network_control;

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
    if failures.is_empty() {
        println!("GATES PASS");
    } else {
        for failure in failures {
            eprintln!("FAIL {failure}");
        }
        std::process::exit(1);
    }
}

async fn run_gates(capacity: bool) -> Vec<String> {
    let mut failures = Vec::<String>::new();
    host::print(&host::measure().await);

    let b1 = b1_local_tell().await;
    println!("B1 {b1:.3e} tell/s");
    if !b1.is_finite() || b1 < 1_000_000.0 {
        failures.push(format!("B1 {b1:.3e} < 1e6 tell/s"));
    }

    let b2 = b2_local_ask().await;
    println!("B2 {b2:.3e} ask/s");
    if !b2.is_finite() || b2 <= 0.0 {
        failures.push("B2 did not complete a local oneshot ask".into());
    }

    let b3 = b3_tcp_tell().await;
    println!("B3 {b3:.3e} tell/s");
    if !b3.is_finite() || b3 < 100_000.0 {
        failures.push(format!("B3 {b3:.3e} < 1e5 tell/s"));
    }

    let b4 = b4_busy().await;
    println!(
        "B4 observed={} accepted={} latency={:.1}us",
        b4.observed, b4.accepted, b4.latency_us
    );
    let app_credit = kxed_fabric::INITIAL_CREDIT - kxed_fabric::PROBE_CREDIT_RESERVE;
    if !b4.observed || b4.accepted != u64::from(app_credit) {
        failures.push(format!("B4 did not exhaust exactly {app_credit} credits"));
    }
    if !b4.latency_us.is_finite() || b4.latency_us > B4_BUSY_LIMIT_US {
        failures.push(format!("B4 Busy took {:.1}us", b4.latency_us));
    }

    let b4b = b4b_ok().await;
    println!("B4b {b4b}");
    if !b4b {
        failures.push("B4b bilateral asks did not complete through the reply lane".into());
    }

    match framework::run().await {
        Ok(measurement) => {
            framework::print(&measurement);
            failures.extend(framework::failures(&measurement));
        }
        Err(error) => failures.push(format!("framework measurement failed: {error}")),
    }
    if !capacity {
        return failures;
    }

    match capacity::sweep().await {
        Ok(measurements) => {
            capacity::print(&measurements);
            failures.extend(capacity::failures(&measurements));
        }
        Err(error) => failures.push(format!("capacity measurement failed: {error}")),
    }
    failures
}
