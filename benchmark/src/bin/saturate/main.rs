//! 边界超限稳定性：对单个上限持续施加超限负载，按秒采样 RSS 与 fd，报告 p50/p99/p999，撤负载后探测恢复。
//! 用法 `kxed-saturate <L编号>...`、`kxed-saturate all` 或 `--list`；`KXED_SATURATE_SECS` 覆盖默认 60s 窗口。

mod drivers;
mod histogram;
mod process;
mod run;

use std::time::Duration;

const DEFAULT_WINDOW_SECS: u64 = 60;

fn main() {
    kxed_bench::require_release_build();
    kxed_bench::init_app_logging();
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.is_empty() || args.iter().any(|arg| arg == "--list") {
        for driver in drivers::ALL {
            println!("{} {}", driver.id, driver.boundary);
        }
        return;
    }
    let selected: Vec<&drivers::Driver> = if args.iter().any(|arg| arg == "all") {
        drivers::ALL.iter().collect()
    } else {
        let mut selected = Vec::new();
        for arg in &args {
            match drivers::ALL
                .iter()
                .find(|driver| driver.id.eq_ignore_ascii_case(arg))
            {
                Some(driver) => selected.push(driver),
                None => {
                    eprintln!("unknown boundary {arg}; see --list");
                    std::process::exit(2);
                }
            }
        }
        selected
    };
    let window = match std::env::var("KXED_SATURATE_SECS") {
        Ok(value) => match value.parse::<u64>() {
            Ok(seconds) if seconds >= 2 => Duration::from_secs(seconds),
            _ => {
                eprintln!("KXED_SATURATE_SECS must be an integer of at least 2");
                std::process::exit(2);
            }
        },
        Err(_) => Duration::from_secs(DEFAULT_WINDOW_SECS),
    };
    let runtime = match tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
    {
        Ok(runtime) => runtime,
        Err(error) => {
            eprintln!("kxed-saturate runtime: {error}");
            std::process::exit(2);
        }
    };
    let mut failed = false;
    for driver in selected {
        match runtime.block_on((driver.run)(window)) {
            Ok(report) => {
                report.print(driver.id);
                failed |= !report.passed();
            }
            Err(error) => {
                println!("SAT {} FAIL setup: {error}", driver.id);
                failed = true;
            }
        }
    }
    if failed {
        std::process::exit(1);
    }
    println!("SATURATE PASS");
}
