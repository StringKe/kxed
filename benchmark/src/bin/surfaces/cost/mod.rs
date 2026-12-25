pub(crate) mod serve;

use crate::targets::support::{IO_LIMIT, WsSocket, text};
use kxed::serde_json::{Value, json};
use std::net::SocketAddr;
use std::process::Stdio;
use std::time::{Duration, Instant};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::TcpStream;
use tokio::process::{Child, Command};

const MODES: [&str; 2] = ["kxed", "tungstenite"];
const STARTUPS: usize = 5;
const SETTLE: Duration = Duration::from_secs(5);
const IDLE_WINDOW: Duration = Duration::from_secs(10);
const CONNECTIONS: usize = 1_000;
const CONNECTION_SETTLE: Duration = Duration::from_secs(2);
const FLEET: usize = 10;
const READY_LIMIT: Duration = Duration::from_secs(30);

struct Server {
    child: Child,
    ready_ms: f64,
    spawn_to_ready_ms: f64,
    http: SocketAddr,
    ws: SocketAddr,
}

/// S20：启动耗时、空闲内存与 CPU、每条空闲 WebSocket 连接的内存和 10 进程同时启动。
/// 只在本机放置下运行，每个被测服务是独立子进程，客户端连接在本进程，内存差只归属服务端。
pub(crate) async fn run() -> Result<Vec<String>, String> {
    kxed_bench::process::raise_fd_limit(CONNECTIONS as u64 * 2 + 1_024)?;
    let mut failures = Vec::new();
    for mode in MODES {
        match measure(mode).await {
            Ok(report) => {
                println!("SURFACE_COST {report}");
                if mode == "kxed" {
                    failures.extend(over_budget(&report));
                }
            }
            Err(error) => failures.push(format!("S20 mode={mode}: {error}")),
        }
    }
    Ok(failures)
}

/// kxed 模式的成本上限，取值与依据见 `benchmark/docs/BENCH.md` 第 3.9 节 S20。
const BUDGETS: [(&str, f64); 5] = [
    ("ready_ms_median", 400.0),
    ("idle_memory_bytes", 14_155_776.0),
    ("idle_cpu_fraction", 0.03),
    ("memory_per_connection_bytes", 196_608.0),
    ("fleet_memory_ratio", 1.2),
];

/// 绝对内存上限按 macOS `phys_footprint` 设定，Linux 的 RSS 含共享库常驻页，这两项只报告。
const MACOS_ONLY: [&str; 2] = ["idle_memory_bytes", "memory_per_connection_bytes"];

fn over_budget(report: &Value) -> Vec<String> {
    BUDGETS
        .iter()
        .filter(|(key, _)| cfg!(target_os = "macos") || !MACOS_ONLY.contains(key))
        .filter_map(|(key, limit)| {
            let value = report[*key].as_f64().unwrap_or(f64::INFINITY);
            (value > *limit).then(|| format!("S20 kxed {key} {value} exceeds {limit}"))
        })
        .collect()
}

async fn measure(mode: &str) -> Result<Value, String> {
    let mut ready = Vec::with_capacity(STARTUPS);
    let mut spawn_to_ready = Vec::with_capacity(STARTUPS);
    for _ in 0..STARTUPS {
        let server = start(mode).await?;
        ready.push(server.ready_ms);
        spawn_to_ready.push(server.spawn_to_ready_ms);
        stop(server).await?;
    }

    let server = start(mode).await?;
    tokio::time::sleep(SETTLE).await;
    let settled = usage(server.http).await?;
    tokio::time::sleep(IDLE_WINDOW).await;
    let idle = usage(server.http).await?;
    let idle_cpu = (idle.cpu_micros - settled.cpu_micros) as f64 / IDLE_WINDOW.as_micros() as f64;
    let mut sockets = Vec::with_capacity(CONNECTIONS);
    for _ in 0..CONNECTIONS {
        sockets.push(
            tokio::time::timeout(IO_LIMIT, WsSocket::connect(server.ws, "/ws"))
                .await
                .map_err(|_| "WebSocket connect timed out".to_string())??,
        );
    }
    tokio::time::sleep(CONNECTION_SETTLE).await;
    let loaded = usage(server.http).await?;
    drop(sockets);
    stop(server).await?;

    let fleet = fleet(mode).await?;
    let fleet_ready = median(fleet.iter().map(|row| row.0).collect());
    let fleet_memory: u64 = fleet.iter().map(|row| row.1).sum();
    Ok(json!({
        "surface": "S20", "mode": mode,
        "ready_ms_median": median(ready.clone()), "ready_ms": ready,
        "spawn_to_ready_ms_median": median(spawn_to_ready),
        "idle_memory_bytes": idle.memory_bytes, "idle_fds": idle.fds, "idle_cpu_fraction": idle_cpu,
        "connections": CONNECTIONS, "fds_with_connections": loaded.fds,
        "memory_per_connection_bytes": loaded.memory_bytes.saturating_sub(idle.memory_bytes) as f64 / CONNECTIONS as f64,
        "fleet": FLEET, "fleet_ready_ms_median": fleet_ready, "fleet_idle_memory_bytes": fleet_memory,
        "fleet_memory_ratio": fleet_memory as f64 / (FLEET as f64 * idle.memory_bytes as f64),
    }))
}

/// 10 个进程同时启动，返回各自的 `ready_ms` 与静置后的内存。
async fn fleet(mode: &str) -> Result<Vec<(f64, u64)>, String> {
    let servers = futures_util::future::try_join_all((0..FLEET).map(|_| start(mode))).await?;
    tokio::time::sleep(SETTLE).await;
    let mut rows = Vec::with_capacity(FLEET);
    for server in servers {
        let memory = usage(server.http).await?.memory_bytes;
        rows.push((server.ready_ms, memory));
        stop(server).await?;
    }
    Ok(rows)
}

async fn start(mode: &str) -> Result<Server, String> {
    let executable = std::env::current_exe().map_err(text)?;
    let spawned = Instant::now();
    let mut child = Command::new(executable)
        .env(serve::SERVE_ENV, mode)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .kill_on_drop(true)
        .spawn()
        .map_err(text)?;
    let stdout = child.stdout.take().ok_or("child stdout is not piped")?;
    let mut lines = BufReader::new(stdout).lines();
    let line = tokio::time::timeout(READY_LIMIT, lines.next_line())
        .await
        .map_err(|_| format!("{mode} server was not ready within {READY_LIMIT:?}"))?
        .map_err(text)?
        .ok_or_else(|| format!("{mode} server exited before it was ready"))?;
    let spawn_to_ready_ms = spawned.elapsed().as_secs_f64() * 1e3;
    let ready: Value = line
        .strip_prefix("READY ")
        .and_then(|body| kxed::serde_json::from_str(body).ok())
        .ok_or_else(|| format!("unexpected server line {line}"))?;
    let address = |key: &str| {
        ready[key]
            .as_str()
            .and_then(|value| value.parse().ok())
            .ok_or_else(|| format!("READY line omitted {key}"))
    };
    Ok(Server {
        ready_ms: ready["ready_ms"]
            .as_f64()
            .ok_or("READY line omitted ready_ms")?,
        spawn_to_ready_ms,
        http: address("http")?,
        ws: address("ws")?,
        child,
    })
}

async fn stop(mut server: Server) -> Result<(), String> {
    drop(server.child.stdin.take());
    let status = tokio::time::timeout(READY_LIMIT, server.child.wait())
        .await
        .map_err(|_| "server did not exit after stdin closed".to_string())?
        .map_err(text)?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("server exited with {status}"))
    }
}

struct Usage {
    memory_bytes: u64,
    fds: u64,
    cpu_micros: u64,
}

async fn usage(addr: SocketAddr) -> Result<Usage, String> {
    let exchange = async {
        let mut stream = TcpStream::connect(addr).await.map_err(text)?;
        stream
            .write_all(
                format!("GET /cost HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\n\r\n")
                    .as_bytes(),
            )
            .await
            .map_err(text)?;
        let mut response = Vec::new();
        stream.read_to_end(&mut response).await.map_err(text)?;
        Ok::<_, String>(response)
    };
    let response = tokio::time::timeout(IO_LIMIT, exchange)
        .await
        .map_err(|_| "usage request timed out".to_string())??;
    let text_body = String::from_utf8_lossy(&response);
    let body: Value = text_body
        .find('{')
        .and_then(|start| kxed::serde_json::from_str(text_body[start..].trim_end()).ok())
        .ok_or_else(|| format!("unexpected usage response {text_body}"))?;
    let field = |key: &str| {
        body[key]
            .as_u64()
            .ok_or_else(|| format!("usage omitted {key}: {body}"))
    };
    Ok(Usage {
        memory_bytes: field("memory_bytes")?,
        fds: field("fds")?,
        cpu_micros: field("cpu_micros")?,
    })
}

fn median(mut values: Vec<f64>) -> f64 {
    values.sort_by(f64::total_cmp);
    values.get(values.len() / 2).copied().unwrap_or(0.0)
}
