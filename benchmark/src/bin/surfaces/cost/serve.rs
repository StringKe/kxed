use crate::targets::support::{config, text};
use kxed::axum;
use kxed::axum::extract::ws::WebSocketUpgrade;
use kxed::axum::response::Response;
use kxed::axum::routing::get;
use kxed::net::Ws;
use kxed::serde_json::json;
use kxed::{App, AppErr};
use std::time::Instant;
use tokio::io::AsyncReadExt;
use tokio::net::TcpListener;

pub(crate) const SERVE_ENV: &str = "KXED_BENCH_SURFACES_COST_SERVE";
const DESCRIPTORS: u64 = 8_192;

/// 子进程启动被测服务，stdout 输出一行 `READY {...}`，stdin 关闭时退出；`ready_ms` 从 `main` 入口计起。
pub(crate) async fn serve(mode: &str, entered: Instant) -> Result<(), String> {
    kxed_bench::process::raise_fd_limit(DESCRIPTORS)?;
    match mode {
        "kxed" => {
            let running = App::new()
                .config(config(&[])?)
                .routes(|routes| {
                    routes.route("/cost", kxed::http::get(usage));
                })
                .ws("/ws", hold_kxed)
                .start()
                .await
                .map_err(text)?;
            let ws = running.ws_addr().ok_or("WebSocket listener is disabled")?;
            ready(entered, running.http_addr(), ws);
            wait_for_stdin_close().await;
            running.shutdown().await.map_err(text)
        }
        "axum" => {
            let listener = TcpListener::bind("127.0.0.1:0").await.map_err(text)?;
            let addr = listener.local_addr().map_err(text)?;
            let app = axum::Router::new()
                .route("/cost", get(usage))
                .route("/ws", get(hold_axum));
            let server = tokio::spawn(async move {
                let _ = axum::serve(listener, app).await;
            });
            ready(entered, addr, addr);
            wait_for_stdin_close().await;
            server.abort();
            Ok(())
        }
        other => Err(format!("S20 has no mode {other}")),
    }
}

fn ready(entered: Instant, http: std::net::SocketAddr, ws: std::net::SocketAddr) {
    println!(
        "READY {}",
        json!({"ready_ms": entered.elapsed().as_secs_f64() * 1e3, "http": http.to_string(), "ws": ws.to_string()})
    );
}

async fn wait_for_stdin_close() {
    let mut sink = Vec::new();
    let _ = tokio::io::stdin().read_to_end(&mut sink).await;
}

async fn usage() -> String {
    let now = kxed_bench::process::usage();
    let cpu = kxed_bench::resources::capture();
    match (now, cpu) {
        (Ok(now), Ok(cpu)) => {
            json!({"memory_bytes": now.memory_bytes, "fds": now.fds, "cpu_micros": cpu.cpu_micros})
                .to_string()
        }
        (Err(error), _) | (_, Err(error)) => json!({ "error": error }).to_string(),
    }
}

/// 测量端直接丢弃连接而不发 close 帧，与 axum 对照一致按连接结束处理。
async fn hold_kxed(mut ws: Ws) -> Result<(), AppErr> {
    while let Ok(Some(_)) = ws.recv().await {}
    Ok(())
}

async fn hold_axum(upgrade: WebSocketUpgrade) -> Response {
    upgrade
        .read_buffer_size(kxed_bench::WEBSOCKET_READ_BUFFER)
        .on_upgrade(|mut socket| async move { while let Some(Ok(_)) = socket.recv().await {} })
}
