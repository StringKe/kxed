use super::support::{payload, runtime_config, text, WsMessage, WsSocket, IO_LIMIT};
use crate::load::{CallFuture, Client, Outcome, StopFuture, Target};
use kxed::axum;
use kxed::axum::extract::ws::{Message, WebSocketUpgrade};
use kxed::axum::response::Response;
use kxed::axum::routing::get;
use kxed::{App, AppErr, Ws, WsFrame};
use std::net::SocketAddr;
use tokio::net::TcpListener;

const PAYLOAD_BYTES: usize = 64;

/// kxed 模式经 `App::ws` 注册的业务 handler 回显二进制帧；axum 模式是同一升级协议下裸 `WebSocketUpgrade` 回显，
/// 只差框架的连接生命周期管理、presence 装配与出站写队列。
pub(super) async fn setup(mode: String) -> Result<Target, String> {
    let (addr, stop): (SocketAddr, StopFuture) = match mode.as_str() {
        "kxed" => {
            let running = App::new()
                .runtime_config(runtime_config(&[])?)
                .ws("/ws", echo_kxed)
                .start()
                .await
                .map_err(text)?;
            let addr = running.ws_addr().ok_or("WebSocket listener is disabled")?;
            (
                addr,
                Box::pin(async move { running.shutdown().await.map_err(text) }),
            )
        }
        "axum" => {
            let listener = TcpListener::bind("127.0.0.1:0").await.map_err(text)?;
            let addr = listener.local_addr().map_err(text)?;
            let app = axum::Router::new().route("/ws", get(echo_axum));
            let server = tokio::spawn(async move {
                let _ = axum::serve(listener, app).await;
            });
            (
                addr,
                Box::pin(async move {
                    server.abort();
                    Ok(())
                }),
            )
        }
        other => return Err(format!("S5 has no mode {other}")),
    };
    Ok(Target::new(
        move || {
            Box::pin(async move {
                Ok(Box::new(Echo {
                    socket: WsSocket::connect(addr, "/ws").await?,
                    sequence: 0,
                }) as Box<dyn Client>)
            })
        },
        stop,
    ))
}

async fn echo_kxed(mut ws: Ws) -> Result<(), AppErr> {
    while let Some(frame) = ws.recv().await? {
        let WsFrame::Binary(bytes) = frame else {
            let status = axum::http::StatusCode::BAD_REQUEST;
            return Err(AppErr::new(status, "S5 expects binary frames"));
        };
        if ws.send_bytes(bytes).is_err() {
            break;
        }
    }
    Ok(())
}

async fn echo_axum(upgrade: WebSocketUpgrade) -> Response {
    let upgrade = upgrade.read_buffer_size(kxed_bench::WEBSOCKET_READ_BUFFER);
    upgrade.on_upgrade(|mut socket| async move {
        while let Some(Ok(Message::Binary(bytes))) = socket.recv().await {
            if socket.send(Message::Binary(bytes)).await.is_err() {
                break;
            }
        }
    })
}

struct Echo {
    socket: WsSocket,
    sequence: u64,
}

impl Client for Echo {
    fn call(&mut self) -> CallFuture<'_> {
        Box::pin(async move {
            self.sequence += 1;
            let request = payload(self.sequence, PAYLOAD_BYTES);
            let exchange = async {
                self.socket.send_binary(&request).await?;
                self.socket.recv().await
            };
            let response = tokio::time::timeout(IO_LIMIT, exchange)
                .await
                .map_err(|_| "echo timed out".to_string())??;
            match response {
                WsMessage::Binary(bytes) if bytes == request => Ok(Outcome::Accepted),
                WsMessage::Binary(_) => {
                    Err(format!("echo {} returned a different frame", self.sequence))
                }
                WsMessage::Text(_) => Err(format!("echo {} returned a text frame", self.sequence)),
            }
        })
    }
}
