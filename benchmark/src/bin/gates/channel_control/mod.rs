mod fabric;
mod tcp;

use bytes::Bytes;
use kxed_bench::{percentile_us, resources};
use std::time::{Duration, Instant};

pub(super) fn requested() -> bool {
    std::env::args().any(|arg| arg == "--channel-control")
}

pub(super) fn main() {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("channel control runtime");
    if let Err(error) = runtime.block_on(run()) {
        eprintln!("CHANNEL_CONTROL FAIL: {error}");
        std::process::exit(1);
    }
}

async fn run() -> Result<(), String> {
    let args: Vec<_> = std::env::args().skip(2).collect();
    let (only, sizes) = match args.as_slice() {
        [] => (None, None),
        [mode, payload, window] if ["tcp", "fabric"].contains(&mode.as_str()) => {
            (Some(mode.as_str()), Some((payload, window)))
        }
        [payload, window] => (None, Some((payload, window))),
        _ => {
            return Err(
                "usage: kxed-gates --channel-control [[tcp|fabric] 64|1024|16384 1|32|256]".into(),
            );
        }
    };
    let selected = match sizes {
        Some((payload, window)) => Some((
            payload.parse::<usize>().map_err(|_| "invalid payload")?,
            window.parse::<usize>().map_err(|_| "invalid window")?,
        )),
        None => None,
    };
    let duration_ms = std::env::var("KXED_BENCH_GATES_CHANNEL_CONTROL_DURATION_MS")
        .unwrap_or_else(|_| "500".into())
        .parse::<u64>()
        .map_err(|_| "invalid channel duration")?;
    if !(100..=60_000).contains(&duration_ms) {
        return Err("channel duration must be 100..=60000ms".into());
    }
    if selected.is_some_and(|(payload, window)| {
        ![64, 1024, 16384].contains(&payload) || ![1, 32, 256].contains(&window)
    }) {
        return Err("unsupported channel payload or window".into());
    }
    println!(
        "CHANNEL_CONFIG pid={} runtime_threads=1 payload_bytes=64,1024,16384 windows=1,32,256 duration_ms={duration_ms} repetitions=3 tcp_nodelay=true",
        std::process::id()
    );
    for payload in [64, 1024, 16384] {
        for window in [1, 32, 256] {
            for repetition in 1..=3 {
                let modes = if repetition % 2 == 0 {
                    ["fabric", "tcp"]
                } else {
                    ["tcp", "fabric"]
                };
                for mode in modes {
                    if only.is_some_and(|only| only != mode)
                        || selected.is_some_and(|selection| selection != (payload, window))
                    {
                        continue;
                    }
                    let before = resources::capture()?;
                    let started = Instant::now();
                    let duration = Duration::from_millis(duration_ms);
                    let (mut latencies, busy) = match mode {
                        "tcp" => (tcp::run(payload, window, duration).await?, 0),
                        _ => fabric::run(payload, window, duration).await?,
                    };
                    let elapsed = started.elapsed().as_secs_f64();
                    let after = resources::capture()?;
                    if latencies.is_empty() {
                        return Err("channel completed no round trips".into());
                    }
                    println!(
                        "CHANNEL_SAMPLE {}",
                        kxed::serde_json::json!({
                            "mode": mode, "payload_bytes": payload, "window": window, "repetition": repetition,
                            "completed": latencies.len(), "busy": busy, "elapsed_seconds": elapsed,
                            "round_trips_per_second": latencies.len() as f64 / elapsed,
                            "p50_us": percentile_us(&mut latencies, 0.50), "p99_us": percentile_us(&mut latencies, 0.99),
                            "cpu_seconds": (after.cpu_micros - before.cpu_micros) as f64 / 1_000_000.0,
                            "peak_rss_bytes": after.peak_rss_bytes,
                        })
                    );
                }
            }
        }
    }
    Ok(())
}

fn message(sequence: u64, bytes: usize) -> Bytes {
    let mut message = vec![0x5a; bytes];
    message[..8].copy_from_slice(&sequence.to_le_bytes());
    Bytes::from(message)
}
