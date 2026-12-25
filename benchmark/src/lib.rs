use bytes::Bytes;
use kxed_runtime::fabric::{
    AskError, CountingHandler, Dest, EchoHandler, FabricHandle, INITIAL_CREDIT,
    PROBE_CREDIT_RESERVE, Reject, tcp_pair,
};
use std::io::Read;
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

pub mod authz;
pub mod baseline;
pub mod cpu;
pub mod histogram;
pub mod http;
pub mod launch;
pub mod process;
pub mod resources;
pub mod selection;
pub mod tasks;

/// 与 kxed WebSocket 升级的读缓冲相同，axum 对照因此只比较框架开销。
pub const WEBSOCKET_READ_BUFFER: usize = 8 * 1024;

const SAMPLE_TIME: Duration = Duration::from_millis(400);
const CONTROL_FILE_MAX_BYTES: usize = 4_096;

/// 未优化构建的吞吐与延迟不代表框架，测量入口在 debug 构建下直接退出。
pub fn require_release_build() {
    if cfg!(debug_assertions) {
        eprintln!(
            "kxed-bench measures release builds only: cargo build --locked --release -p kxed-bench --bins"
        );
        std::process::exit(2);
    }
}

/// App 进程的框架日志写到 stderr，编排器原样转发；默认只输出 warn 以上，`RUST_LOG` 可覆盖。
pub fn init_app_logging() {
    let filter = tracing_subscriber::EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("warn"));
    let _ = tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_writer(std::io::stderr)
        .try_init();
}

pub fn small() -> Bytes {
    Bytes::from_static(&[0u8; 64])
}

pub fn read_control_file(path: &Path) -> Option<String> {
    let file = std::fs::File::open(path).ok()?;
    let mut source = String::with_capacity(CONTROL_FILE_MAX_BYTES);
    file.take((CONTROL_FILE_MAX_BYTES + 1) as u64)
        .read_to_string(&mut source)
        .ok()?;
    (source.len() <= CONTROL_FILE_MAX_BYTES).then_some(source)
}

pub async fn b1_local_tell() -> f64 {
    let handle = FabricHandle::local_only(CountingHandler::new()).await;
    let payload = small();
    let started = Instant::now();
    let mut accepted = 0u64;
    while started.elapsed() < SAMPLE_TIME {
        for _ in 0..256 {
            match handle.tell(Dest::Local, 40, payload.clone()) {
                Ok(()) => accepted += 1,
                // Busy 时消费线程还没排空；单 CPU 主机上自旋会占满时间片，让出后消费线程才能运行。
                Err(Reject::Busy) => std::thread::yield_now(),
                Err(_) => break,
            }
        }
    }
    let elapsed = started.elapsed();
    handle.shutdown().await;
    accepted as f64 / elapsed.as_secs_f64()
}

pub async fn b2_local_ask() -> f64 {
    let handle = FabricHandle::local_only(Arc::new(EchoHandler)).await;
    let started = Instant::now();
    let mut completed = 0u64;
    while started.elapsed() < SAMPLE_TIME {
        match handle
            .ask(
                Dest::Local,
                40,
                Bytes::from_static(b"ask"),
                Duration::from_secs(1),
            )
            .await
        {
            Ok(_) => completed += 1,
            Err(AskError::Busy | AskError::Overloaded) => tokio::task::yield_now().await,
            Err(_) => break,
        }
    }
    let elapsed = started.elapsed();
    handle.shutdown().await;
    completed as f64 / elapsed.as_secs_f64()
}

pub async fn b3_tcp_tell() -> f64 {
    let (a, b) = tcp_pair(CountingHandler::new(), CountingHandler::new())
        .await
        .expect("B3 direct TCP pair");
    let peer = b.local_id();
    let payload = small();
    let started = Instant::now();
    let mut accepted = 0u64;
    while started.elapsed() < SAMPLE_TIME {
        match a.tell(Dest::Node(peer), 40, payload.clone()) {
            Ok(()) => accepted += 1,
            Err(Reject::Busy) => std::thread::yield_now(),
            Err(_) => break,
        }
    }
    let elapsed = started.elapsed();
    a.shutdown().await;
    b.shutdown().await;
    accepted as f64 / elapsed.as_secs_f64()
}

#[derive(Clone, Copy, Debug)]
pub struct BusyMeasurement {
    pub observed: bool,
    pub accepted: u64,
    pub latency_us: f64,
}

pub async fn b4_busy() -> BusyMeasurement {
    let (a, b) = tcp_pair(CountingHandler::new(), CountingHandler::new())
        .await
        .expect("B4 direct TCP pair");
    let peer = b.local_id();
    b.pause_all_peers(true);
    let mut measurement = BusyMeasurement {
        observed: false,
        accepted: 0,
        latency_us: f64::INFINITY,
    };
    for _ in 0..INITIAL_CREDIT + 32 {
        let call_started = Instant::now();
        match a.tell(Dest::Node(peer), 40, small()) {
            Ok(()) => measurement.accepted += 1,
            Err(Reject::Busy) => {
                measurement.observed = true;
                measurement.latency_us = call_started.elapsed().as_secs_f64() * 1_000_000.0;
                break;
            }
            Err(_) => break,
        }
    }
    b.pause_all_peers(false);
    a.shutdown().await;
    b.shutdown().await;
    measurement
}

/// 固化的 B4b：两次 ask 都先消耗一个 credit，之后任一侧才填满剩余窗口。
pub async fn b4b_ok() -> bool {
    let (a, b) = tcp_pair(Arc::new(EchoHandler), Arc::new(EchoHandler))
        .await
        .expect("B4b direct TCP pair");
    let peer_a = a.local_id();
    let peer_b = b.local_id();
    a.pause_all_peers(true);
    b.pause_all_peers(true);

    let ask_a_handle = a.clone();
    let ask_b_handle = b.clone();
    let ask_ab = tokio::spawn(async move {
        ask_a_handle
            .ask(
                Dest::Node(peer_b),
                40,
                Bytes::from_static(b"a-to-b"),
                Duration::from_secs(2),
            )
            .await
    });
    let ask_ba = tokio::spawn(async move {
        ask_b_handle
            .ask(
                Dest::Node(peer_a),
                40,
                Bytes::from_static(b"b-to-a"),
                Duration::from_secs(2),
            )
            .await
    });

    let asks_entered = tokio::time::timeout(Duration::from_millis(500), async {
        while a.outbound_credit(peer_b) != INITIAL_CREDIT - 1
            || b.outbound_credit(peer_a) != INITIAL_CREDIT - 1
        {
            tokio::task::yield_now().await;
        }
    })
    .await
    .is_ok();

    let mut accepted_ab = 0u32;
    let mut accepted_ba = 0u32;
    if asks_entered {
        while a.tell(Dest::Node(peer_b), 40, small()).is_ok() {
            accepted_ab += 1;
        }
        while b.tell(Dest::Node(peer_a), 40, small()).is_ok() {
            accepted_ba += 1;
        }
    }
    a.pause_all_peers(false);
    b.pause_all_peers(false);

    let results = tokio::time::timeout(Duration::from_secs(2), async {
        (ask_ab.await, ask_ba.await)
    })
    .await;
    let ok = matches!(
        results,
        Ok((
            Ok(Ok(_)) | Ok(Err(AskError::Handler(_))),
            Ok(Ok(_)) | Ok(Err(AskError::Handler(_)))
        ))
    ) && asks_entered
        && accepted_ab == INITIAL_CREDIT - PROBE_CREDIT_RESERVE - 1
        && accepted_ba == INITIAL_CREDIT - PROBE_CREDIT_RESERVE - 1;
    a.shutdown().await;
    b.shutdown().await;
    ok
}

mod protocol;

pub use protocol::{
    BenchCommand, CommandResult, NodeStatus, USER_GATE_PAYLOAD, USER_GATE_UID, epoch_ms,
    nearest_rank, percentile_us, wait_until_epoch,
};
