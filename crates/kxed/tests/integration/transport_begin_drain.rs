//! transport 的 `begin_drain` 只停准入，不关已建连接。其余 plugin 的 `begin_drain`
//! 在逆拓扑里紧跟其后、排在任何 `drain` 之前，业务在那里给客户端发最后一帧，此刻
//! 连接必须还在；关闭动作留在 transport 自己的 `drain`。

use kxed::plugin::{Plugin, PluginResult, PluginStop};
use kxed::prelude::*;
use kxed::{App, RuntimeConfig};
use std::net::SocketAddr;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::sync::{mpsc, oneshot};

const DRAIN_FRAME: &[u8] = b"last-frame-before-close";

/// 让持有 `Tcp` 的 handler 代为写一帧，并把写入结果交回请求方。
type SendRequest = (Bytes, oneshot::Sender<Result<(), Reject>>);

#[derive(Default)]
struct Observed {
    tcp_addr: Option<SocketAddr>,
    http_addr: Option<SocketAddr>,
    connection: Option<mpsc::UnboundedSender<SendRequest>>,
    send_during_begin_drain: Option<Result<(), Reject>>,
    new_tcp_rejected: Option<bool>,
    new_http_status: Option<u16>,
}

type Shared = Arc<Mutex<Observed>>;

/// 自定义 plugin 注册在 transport 之前，逆拓扑里它的 `begin_drain` 紧跟在
/// transport 的 `begin_drain` 之后、任何 `drain` 之前，正是要观测的那个窗口。
struct ObserveDuringBeginDrain(Shared);

impl Plugin for ObserveDuringBeginDrain {
    async fn begin_drain(&mut self, _ctx: PluginStop) -> PluginResult {
        let (tcp_addr, http_addr, connection) = {
            let shared = self.0.lock().unwrap();
            (
                shared.tcp_addr.expect("TCP address"),
                shared.http_addr.expect("HTTP address"),
                shared.connection.clone().expect("established connection"),
            )
        };
        let rejected = tcp_connection_is_refused(tcp_addr).await;
        let status = http_status(http_addr).await;
        let (reply, sent) = oneshot::channel();
        connection
            .send((Bytes::from_static(DRAIN_FRAME), reply))
            .expect("handler is serving");
        let sent = sent.await.expect("handler answered");
        let mut shared = self.0.lock().unwrap();
        shared.new_tcp_rejected = Some(rejected);
        shared.new_http_status = Some(status);
        shared.send_during_begin_drain = Some(sent);
        Ok(())
    }
}

const UNREFUSED_WINDOW: Duration = Duration::from_secs(2);

/// 被拒的新连接由 accept 循环立刻丢弃，客户端读到 EOF；没被拒时连接会一直挂着，
/// 读超时因此是「未被拒」的证据。
async fn tcp_connection_is_refused(addr: SocketAddr) -> bool {
    let Ok(mut stream) = tokio::net::TcpStream::connect(addr).await else {
        return true;
    };
    let mut byte = [0_u8; 1];
    match tokio::time::timeout(UNREFUSED_WINDOW, stream.read(&mut byte)).await {
        Ok(Ok(0)) => true,
        Ok(_) => false,
        Err(_) => false,
    }
}

async fn http_status(addr: SocketAddr) -> u16 {
    let mut stream = tokio::net::TcpStream::connect(addr)
        .await
        .expect("HTTP connect");
    let request = format!("GET /probe HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\n\r\n");
    stream
        .write_all(request.as_bytes())
        .await
        .expect("HTTP request");
    let mut response = Vec::new();
    stream
        .read_to_end(&mut response)
        .await
        .expect("HTTP response");
    String::from_utf8_lossy(&response)
        .lines()
        .next()
        .and_then(|line| line.split_whitespace().nth(1))
        .and_then(|code| code.parse().ok())
        .expect("HTTP status line")
}

async fn read_frame(stream: &mut tokio::net::TcpStream) -> Vec<u8> {
    let length = stream.read_u32_le().await.expect("frame length") as usize;
    let mut body = vec![0_u8; length];
    stream.read_exact(&mut body).await.expect("frame body");
    body
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn begin_drain_stops_admission_while_established_connections_stay_writable() {
    let shared: Shared = Arc::new(Mutex::new(Observed::default()));
    let handler_slot = shared.clone();
    let running = App::new()
        .runtime_config(RuntimeConfig::ephemeral().expect("runtime config"))
        .http_bind("127.0.0.1:0".parse().unwrap())
        .routes(|router| {
            router.get("/probe", || async { "ok" });
        })
        .plugin(ObserveDuringBeginDrain(shared.clone()))
        .tcp(
            "main",
            TcpService::new(move |mut socket: Tcp| {
                let slot = handler_slot.clone();
                async move {
                    let (sender, mut requests) = mpsc::unbounded_channel::<SendRequest>();
                    // 只留第一条连接：用例后面还会开探测连接，覆盖掉这个槽位就等于
                    // 在 begin_drain 里往一条已经被客户端丢弃的连接写。
                    slot.lock().unwrap().connection.get_or_insert(sender);
                    socket.send_bytes(Bytes::from_static(b"ready"))?;
                    loop {
                        tokio::select! {
                            frame = socket.recv() => if frame?.is_none() { return Ok(()) },
                            Some((bytes, reply)) = requests.recv() => {
                                let _ = reply.send(socket.send_bytes(bytes));
                            }
                        }
                    }
                }
            }),
        )
        .start()
        .await
        .expect("start");

    let tcp_addr = running.tcp_addr("main").expect("TCP bound");
    let http_addr = running.http;
    {
        let mut state = shared.lock().unwrap();
        state.tcp_addr = Some(tcp_addr);
        state.http_addr = Some(http_addr);
    }

    let mut stream = tokio::net::TcpStream::connect(tcp_addr)
        .await
        .expect("TCP connect");
    assert_eq!(read_frame(&mut stream).await, b"ready");
    assert_eq!(http_status(http_addr).await, 200, "probe before drain");
    assert!(
        !tcp_connection_is_refused(tcp_addr).await,
        "a new connection must be accepted while the process is serving"
    );

    let shutdown = tokio::spawn(async move { running.shutdown().await });

    assert_eq!(
        read_frame(&mut stream).await,
        DRAIN_FRAME,
        "the established connection stopped delivering during begin_drain"
    );
    let closed = tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, stream.read_u32_le())
        .await
        .expect("drain closes the connection");
    assert!(
        closed.is_err(),
        "drain must close the established connection"
    );

    shutdown.await.expect("shutdown task").expect("shutdown");

    let state = shared.lock().unwrap();
    assert_eq!(
        state.send_during_begin_drain,
        Some(Ok(())),
        "an established connection must stay writable during begin_drain"
    );
    assert_eq!(
        state.new_tcp_rejected,
        Some(true),
        "begin_drain must stop admitting new TCP connections"
    );
    assert_eq!(
        state.new_http_status,
        Some(503),
        "begin_drain must answer new HTTP requests with an explicit shutdown status"
    );
}
