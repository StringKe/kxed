//! 服务端进程被 SIGSTOP 跨过读空闲期限，冻结期间对端发了一帧：SIGCONT 之后服务端先读到这一帧并回显，连接不按读空闲关闭。
//! Linux 上 SIGCONT 后第一次 `epoll_wait` 返回 EINTR（signal(7)），driver 这一轮没有派发就绪事件就处理了已过期的计时器；macOS 没有这种 EINTR，那里通过不构成复查生效的证据。
//! 子进程是本测试 binary 的 `server_entry` 用例。

use crate::transport_limits::{metric, transport_config};
use crate::transport_read_timeouts::echo_tcp;
use futures_util::{SinkExt, StreamExt};
use kxed::app::AddrFile;
use kxed::net::{TcpService, Ws, WsFrame};
use kxed::prelude::*;
use kxed::serde_json::json;
use kxed_core::testing::EVENT_LIMIT;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio_tungstenite::tungstenite::Message;

const ADDR_ENV: &str = "KXED_TEST_FROZEN_PEER_ADDR";
const SERVER: &str = "transport_frozen_peer::server_entry";
/// 冻结跨过两个 1s 读空闲期限，恢复时期限确定已过。
const FROZEN_FOR: Duration = Duration::from_millis(2_500);
const POLL: Duration = Duration::from_millis(20);
const TCP_FRAME: [u8; 5] = [1, 0, 0, 0, b'x'];
const READ_IDLE: &str =
    "kxed_connection_read_timeout_total{protocol=\"websocket\",reason=\"read_idle\"}";

async fn echo_ws(mut socket: Ws) -> Result<(), AppErr> {
    while let Some(frame) = socket.recv().await? {
        if let WsFrame::Text(text) = frame {
            socket.send_text(text)?;
        }
    }
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "child process entry of the frozen peer test"]
async fn server_entry() {
    let addr_file = std::env::var(ADDR_ENV).unwrap_or_else(|_| panic!("{ADDR_ENV} must be set"));
    let running = App::new()
        .config(transport_config(&[
            ("server.websocket.read_idle_timeout", json!("1s")),
            ("server.tcp.read_idle_timeout", json!("1s")),
            ("server.addr_file", json!(addr_file)),
        ]))
        .ws("/echo", echo_ws)
        .tcp("main", TcpService::new(echo_tcp))
        .start()
        .await
        .expect("start");
    std::future::pending::<()>().await;
    drop(running);
}

/// 丢弃即 SIGKILL，冻结中的子进程同样被结束。
struct Server {
    child: Child,
    addrs: AddrFile,
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Server {
    async fn spawn(addr_file: &Path) -> Self {
        let mut child = Command::new(std::env::current_exe().expect("test executable"))
            .args(["--exact", SERVER, "--ignored", "--nocapture"])
            .env(ADDR_ENV, addr_file)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .spawn()
            .expect("spawn server");
        let ready = tokio::time::timeout(EVENT_LIMIT, async {
            loop {
                if let Some(status) = child.try_wait().expect("server status") {
                    panic!("server exited with {status} before becoming ready");
                }
                if let Ok(addrs) = AddrFile::read(addr_file) {
                    return addrs;
                }
                tokio::time::sleep(POLL).await;
            }
        })
        .await;
        match ready {
            Ok(addrs) => Self { child, addrs },
            Err(_) => {
                let _ = child.kill();
                panic!("server did not write its address file");
            }
        }
    }

    fn signal(&self, signal: &str) {
        let status = Command::new("kill")
            .args([signal, &self.child.id().to_string()])
            .status()
            .expect("run kill");
        assert!(status.success(), "kill {signal} failed");
    }

    fn stopped(&self) -> bool {
        let output = Command::new("ps")
            .args(["-o", "state=", "-p", &self.child.id().to_string()])
            .output()
            .expect("run ps");
        String::from_utf8_lossy(&output.stdout)
            .trim_start()
            .starts_with('T')
    }

    async fn freeze(&self) {
        self.signal("-STOP");
        tokio::time::timeout(EVENT_LIMIT, async {
            while !self.stopped() {
                tokio::time::sleep(POLL).await;
            }
        })
        .await
        .expect("the server stops");
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn frames_sent_while_the_server_is_frozen_past_read_idle_are_read_after_sigcont() {
    let directory = tempfile::tempdir().expect("temp dir");
    let server = Server::spawn(&directory.path().join("server.addr")).await;
    let ws_addr = server.addrs.ws.unwrap_or(server.addrs.http);
    let (mut ws, _) = tokio_tungstenite::connect_async(format!("ws://{ws_addr}/echo"))
        .await
        .expect("connect WebSocket");
    let mut tcp = tokio::net::TcpStream::connect(server.addrs.tcp["main"])
        .await
        .expect("connect TCP");
    // 先完成一次帧往返：之后的等待按 1s 读空闲计时，冻结才越过它；否则生效的是 10s 首帧期限。
    tcp.write_all(&TCP_FRAME)
        .await
        .expect("send first TCP frame");
    let mut first = [0_u8; TCP_FRAME.len()];
    tokio::time::timeout(EVENT_LIMIT, tcp.read_exact(&mut first))
        .await
        .expect("the first TCP frame is echoed")
        .expect("read the first TCP echo");
    assert_eq!(first, TCP_FRAME);
    // 不发也不读：不读就不会回应恢复后补发的 Ping，这条连接在复查后按读空闲关闭。
    let (mut silent, _) = tokio_tungstenite::connect_async(format!("ws://{ws_addr}/echo"))
        .await
        .expect("connect silent WebSocket");

    server.freeze().await;
    ws.send(Message::text("sent while frozen"))
        .await
        .expect("send WebSocket frame");
    tcp.write_all(&TCP_FRAME).await.expect("send TCP frame");
    tokio::time::sleep(FROZEN_FOR).await;
    server.signal("-CONT");

    tokio::time::timeout(EVENT_LIMIT, async {
        while metric(server.addrs.http, READ_IDLE).await == 0 {
            tokio::time::sleep(POLL).await;
        }
    })
    .await
    .expect("the silent WebSocket is closed by read idle after SIGCONT");

    let echoed = tokio::time::timeout(EVENT_LIMIT, async {
        loop {
            match ws.next().await {
                Some(Ok(Message::Text(text))) => return Some(text.to_string()),
                Some(Ok(Message::Close(_)) | Err(_)) | None => return None,
                Some(Ok(_)) => {}
            }
        }
    })
    .await
    .expect("the WebSocket answers after SIGCONT");
    assert_eq!(
        echoed.as_deref(),
        Some("sent while frozen"),
        "the WebSocket was closed by read idle instead of reading the frame"
    );
    let mut echo = [0_u8; TCP_FRAME.len()];
    tokio::time::timeout(EVENT_LIMIT, tcp.read_exact(&mut echo))
        .await
        .expect("the TCP connection answers after SIGCONT")
        .expect("the TCP connection was closed by read idle instead of reading the frame");
    assert_eq!(echo, TCP_FRAME);
    assert_eq!(
        metric(server.addrs.http, READ_IDLE).await,
        1,
        "only the silent WebSocket hit read idle"
    );
    let ended = tokio::time::timeout(EVENT_LIMIT, async {
        while let Some(Ok(message)) = silent.next().await {
            if message.is_close() {
                break;
            }
        }
    })
    .await;
    assert!(ended.is_ok(), "the silent WebSocket ends after read idle");
}
