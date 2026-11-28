mod http;

use super::{WorkerResult, ASK_MS, CPU_MS, HTTP_MS, PHASE_GAP_MS, TELL_MS};
use bytes::Bytes;
use kxed_bench::{epoch_ms, small, wait_until_epoch};
use kxed_runtime::fabric::{AskError, CountingHandler, Dest, EchoHandler, FabricHandle};
use std::sync::Arc;
use std::time::{Duration, Instant};

pub(super) fn main() {
    let runtime = match tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    {
        Ok(runtime) => runtime,
        Err(error) => {
            eprintln!("capacity worker runtime: {error}");
            std::process::exit(2);
        }
    };
    match runtime.block_on(run()) {
        Ok(result) => println!(
            "CAPACITY {} {} {} {} {}",
            result.pid, result.tell, result.ask, result.cpu, result.http
        ),
        Err(error) => {
            eprintln!("capacity worker: {error}");
            std::process::exit(2);
        }
    }
}

async fn run() -> Result<WorkerResult, String> {
    let start_ms = parse_env("KXED_BENCH_GATES_CAPACITY_START_MS")?;
    let tell_ms = parse_env("KXED_BENCH_GATES_CAPACITY_TELL_MS")?;
    let ask_ms = parse_env("KXED_BENCH_GATES_CAPACITY_ASK_MS")?;
    let cpu_ms = parse_env("KXED_BENCH_GATES_CAPACITY_CPU_MS")?;
    let http_ms = parse_env("KXED_BENCH_GATES_CAPACITY_HTTP_MS")?;
    let gap_ms = parse_env("KXED_BENCH_GATES_CAPACITY_PHASE_GAP_MS")?;
    if tell_ms != TELL_MS
        || ask_ms != ASK_MS
        || cpu_ms != CPU_MS
        || http_ms != HTTP_MS
        || gap_ms != PHASE_GAP_MS
    {
        return Err("capacity worker parameters differ from the release contract".into());
    }

    let http_runtime = http::start().await?;
    let tell_handle = FabricHandle::local_only(CountingHandler::new()).await;
    let ask_handle = FabricHandle::local_only(Arc::new(EchoHandler)).await;
    let tell_worker = tell_handle.clone();
    let tell = tokio::task::spawn_blocking(move || {
        wait_wall_clock(start_ms);
        run_tell(&tell_worker, Duration::from_millis(tell_ms))
    })
    .await
    .map_err(|error| error.to_string())?;
    tell_handle.shutdown().await;

    let ask_start_ms = start_ms + tell_ms + gap_ms;
    wait_until_epoch(ask_start_ms).await;
    let ask = run_ask(&ask_handle, Duration::from_millis(ask_ms)).await?;
    ask_handle.shutdown().await;

    let cpu_start_ms = ask_start_ms + ask_ms + gap_ms;
    let cpu = tokio::task::spawn_blocking(move || {
        wait_wall_clock(cpu_start_ms);
        run_cpu(Duration::from_millis(cpu_ms))
    })
    .await
    .map_err(|error| error.to_string())?;
    let http_start_ms = cpu_start_ms + cpu_ms + gap_ms;
    wait_until_epoch(http_start_ms).await;
    let http = http::run(http_runtime.http_addr(), Duration::from_millis(http_ms)).await?;
    http_runtime
        .shutdown()
        .await
        .map_err(|error| format!("HTTP runtime shutdown: {error}"))?;
    Ok(WorkerResult {
        pid: std::process::id(),
        tell,
        ask,
        cpu,
        http,
    })
}

fn run_tell(handle: &FabricHandle, duration: Duration) -> u64 {
    let payload = small();
    let started = Instant::now();
    let mut count = 0u64;
    while started.elapsed() < duration {
        if handle.tell(Dest::Local, 40, payload.clone()).is_ok() {
            count += 1;
        } else {
            // 单 CPU 主机上自旋会占满时间片，让出后消费线程才能排空。
            std::thread::yield_now();
        }
    }
    count
}

async fn run_ask(handle: &FabricHandle, duration: Duration) -> Result<u64, String> {
    let started = Instant::now();
    let mut count = 0u64;
    while started.elapsed() < duration {
        match handle
            .ask(
                Dest::Local,
                40,
                Bytes::from_static(b"capacity-ask"),
                Duration::from_secs(1),
            )
            .await
        {
            Ok(_) => count += 1,
            Err(AskError::Busy | AskError::Overloaded) => tokio::task::yield_now().await,
            Err(error) => return Err(format!("local ask failed: {error:?}")),
        }
    }
    Ok(count)
}

fn run_cpu(duration: Duration) -> u64 {
    let started = Instant::now();
    let mut count = 0u64;
    let mut value = 0x9e37_79b9_7f4a_7c15u64;
    while started.elapsed() < duration {
        for _ in 0..256 {
            value ^= value << 7;
            value ^= value >> 9;
            value = value.wrapping_mul(0xd6e8_feb8_6659_fd93);
            std::hint::black_box(value);
            count += 1;
        }
    }
    count
}

fn parse_env(name: &str) -> Result<u64, String> {
    std::env::var(name)
        .map_err(|_| format!("missing {name}"))?
        .parse()
        .map_err(|error| format!("invalid {name}: {error}"))
}

fn wait_wall_clock(target_ms: u64) {
    loop {
        let remaining = target_ms.saturating_sub(epoch_ms());
        if remaining == 0 {
            return;
        }
        if remaining > 2 {
            std::thread::sleep(Duration::from_millis(remaining - 1));
        } else {
            std::thread::yield_now();
        }
    }
}
