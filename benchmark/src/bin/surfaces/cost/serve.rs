use crate::targets::support::{config, text};
use futures_util::StreamExt;
use kxed::net::Ws;
use kxed::serde_json::json;
use kxed::{App, AppErr};
use std::time::Instant;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio_tungstenite::tungstenite::protocol::WebSocketConfig;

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
        "tungstenite" => {
            let listener = TcpListener::bind("127.0.0.1:0").await.map_err(text)?;
            let addr = listener.local_addr().map_err(text)?;
            let server = tokio::spawn(async move {
                let ws_cfg =
                    WebSocketConfig::default().read_buffer_size(kxed_bench::WEBSOCKET_READ_BUFFER);
                while let Ok((mut stream, _)) = listener.accept().await {
                    tokio::spawn(async move {
                        let mut peek = [0u8; 16];
                        let Ok(n) = stream.peek(&mut peek).await else {
                            return;
                        };
                        if peek[..n].starts_with(b"GET /cost") {
                            let mut buf = [0u8; 1024];
                            let _ = stream.read(&mut buf).await;
                            let body = usage().await;
                            let reply = format!(
                                "HTTP/1.1 200 OK\r\ncontent-type: text/plain; charset=utf-8\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{}",
                                body.len(),
                                body
                            );
                            let _ = stream.write_all(reply.as_bytes()).await;
                            return;
                        }
                        let Ok(mut socket) =
                            tokio_tungstenite::accept_async_with_config(stream, Some(ws_cfg)).await
                        else {
                            return;
                        };
                        while let Some(Ok(_)) = socket.next().await {}
                    });
                }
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

/// 测量端直接丢弃连接而不发 close 帧，与基线对照一致按连接结束处理。
async fn hold_kxed(mut ws: Ws) -> Result<(), AppErr> {
    while let Ok(Some(_)) = ws.recv().await {}
    Ok(())
}
