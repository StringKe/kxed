//! HTTP、WebSocket、TCP、UDP 的错误按状态码分级：对端与协议错误记 debug，handler 内部错误与 panic 记 error；
//! 用户 handler 的 panic payload 不经进程 panic hook 写到 stderr，只以源码位置进入日志。

use futures_util::SinkExt;
use kxed::net::{Tcp, TcpService, Udp, UdpService, Ws};
use kxed::prelude::*;
use std::fmt::Debug;
use std::net::SocketAddr;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tracing::field::{Field, Visit};
use tracing::span::{Attributes, Id, Record};
use tracing::{Event, Level, Metadata, Subscriber};

const PANIC_SENTINEL: &str = "private-level-panic-sentinel";

static HOOK_PAYLOADS: Mutex<Vec<String>> = Mutex::new(Vec::new());

#[derive(Clone, Debug)]
struct Captured {
    level: Level,
    fields: Vec<(String, String)>,
}

impl Captured {
    fn field(&self, name: &str) -> Option<&str> {
        self.fields
            .iter()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.as_str())
    }
}

#[derive(Clone, Default)]
struct Capture {
    events: Arc<Mutex<Vec<Captured>>>,
}

impl Subscriber for Capture {
    fn enabled(&self, _metadata: &Metadata<'_>) -> bool {
        true
    }

    fn new_span(&self, _span: &Attributes<'_>) -> Id {
        Id::from_u64(1)
    }

    fn record(&self, _span: &Id, _values: &Record<'_>) {}

    fn record_follows_from(&self, _span: &Id, _follows: &Id) {}

    fn event(&self, event: &Event<'_>) {
        if !event.metadata().target().starts_with("kxed") {
            return;
        }
        let mut fields = Vec::new();
        event.record(&mut Fields(&mut fields));
        self.events.lock().unwrap().push(Captured {
            level: *event.metadata().level(),
            fields,
        });
    }

    fn enter(&self, _span: &Id) {}

    fn exit(&self, _span: &Id) {}
}

struct Fields<'a>(&'a mut Vec<(String, String)>);

impl Visit for Fields<'_> {
    fn record_str(&mut self, field: &Field, value: &str) {
        self.0.push((field.name().to_string(), value.to_string()));
    }

    fn record_debug(&mut self, field: &Field, value: &dyn Debug) {
        self.0
            .push((field.name().to_string(), format!("{value:?}")));
    }
}

fn explode(fuse: bool) -> &'static str {
    if fuse {
        panic!("{PANIC_SENTINEL}");
    }
    "unreachable"
}

#[dispatch]
async fn dispatch_explode(_ctx: &kxed::AppCtx, fuse: bool) -> std::result::Result<u32, AppErr> {
    explode(fuse);
    Ok(0)
}

/// 模拟应用自己安装的 hook（如错误上报）：被框架捕获的 handler panic 不应再带着 payload 到达这里。
fn record_hook_payloads() {
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let payload = info.payload_as_str().unwrap_or_default().to_owned();
        HOOK_PAYLOADS
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(payload);
        previous(info);
    }));
}

async fn wait_for(events: &Arc<Mutex<Vec<Captured>>>, expected: &[(&str, &str)]) -> Captured {
    tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, async {
        loop {
            let found = events.lock().unwrap().iter().find_map(|event| {
                expected
                    .iter()
                    .all(|(key, value)| event.field(key) == Some(*value))
                    .then(|| event.clone())
            });
            if let Some(event) = found {
                return event;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("no tracing event matched {expected:?}"))
}

async fn http_get(addr: SocketAddr, path: &str) -> String {
    let mut stream = tokio::net::TcpStream::connect(addr).await.expect("connect");
    let request = format!("GET {path} HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\n\r\n");
    stream.write_all(request.as_bytes()).await.expect("request");
    let mut response = Vec::new();
    let _ = stream.read_to_end(&mut response).await;
    String::from_utf8_lossy(&response).into_owned()
}

fn assert_panic_logged(event: &Captured) {
    assert_eq!(event.level, Level::ERROR, "{event:?}");
    let location = event.field("location").expect("panic location is logged");
    assert!(location.contains("protocol_error_levels.rs"), "{event:?}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn protocol_errors_are_levelled_by_status_and_handler_panics_stay_off_stderr() {
    record_hook_payloads();
    let capture = Capture::default();
    let events = capture.events.clone();
    tracing::subscriber::set_global_default(capture).expect("install capture subscriber");
    let running = App::new()
        .config(crate::ephemeral::config())
        .http_bind("127.0.0.1:0".parse().unwrap())
        .routes(|router| {
            router.get("/explode", || async { explode(true) });
        })
        .ws("/panic", |_socket: Ws| async move {
            explode(true);
            Ok(())
        })
        .ws("/socket", |mut socket: Ws| async move {
            while socket.recv().await?.is_some() {}
            Ok(())
        })
        .tcp(
            "main",
            TcpService::new(|mut socket: Tcp| async move {
                while socket.recv().await?.is_some() {}
                Ok(())
            }),
        )
        .udp(
            "main",
            UdpService::new(|datagram: Udp| async move {
                match datagram.bytes().as_ref() {
                    b"client" => Err(AppErr::new(
                        kxed::axum::http::StatusCode::BAD_REQUEST,
                        "client",
                    )),
                    b"internal" => Err(AppErr::internal("internal")),
                    _ => {
                        explode(true);
                        Ok(())
                    }
                }
            }),
        )
        .start()
        .await
        .expect("start level probe");

    let exploded = http_get(running.http, "/explode").await;
    assert!(exploded.starts_with("HTTP/1.1 500"), "{exploded:?}");
    let http_panic = wait_for(&events, &[("category", "panic"), ("protocol", "http")]).await;

    let ws = running.ws.expect("WebSocket listener");
    let (_panicked, _) = tokio_tungstenite::connect_async(format!("ws://{ws}/panic"))
        .await
        .expect("WebSocket panic connection");
    let ws_panic = wait_for(&events, &[("category", "panic"), ("protocol", "websocket")]).await;

    let (mut oversized, _) = tokio_tungstenite::connect_async(format!("ws://{ws}/socket"))
        .await
        .expect("WebSocket connection");
    let frame = tokio_tungstenite::tungstenite::Message::binary(vec![7_u8; 64 * 1024 + 1]);
    let _ = oversized.send(frame).await;
    let ws_violation = wait_for(
        &events,
        &[("protocol", "websocket"), ("lifecycle", "finished")],
    )
    .await;

    let mut tcp = tokio::net::TcpStream::connect(running.tcp_addr("main").expect("TCP listener"))
        .await
        .expect("TCP connection");
    tcp.write_all(&[0xff; 8]).await.expect("oversized prefix");
    let tcp_decode = wait_for(&events, &[("handler", "codec"), ("lifecycle", "decode")]).await;
    let tcp_finished = wait_for(&events, &[("protocol", "tcp"), ("lifecycle", "finished")]).await;

    let udp = tokio::net::UdpSocket::bind("127.0.0.1:0")
        .await
        .expect("UDP client");
    let target = running.udp_addr("main").expect("UDP listener");
    for payload in [&b"client"[..], b"internal", b"panic"] {
        udp.send_to(payload, target).await.expect("UDP probe");
    }
    let udp_client = wait_for(&events, &[("protocol", "udp"), ("status", "400")]).await;
    let udp_internal = wait_for(&events, &[("protocol", "udp"), ("status", "500")]).await;
    let udp_panic = wait_for(&events, &[("category", "panic"), ("protocol", "udp")]).await;

    assert!(dispatch_explode(running.app(), true).await.is_err());
    let dispatch_panic =
        wait_for(&events, &[("category", "panic"), ("protocol", "dispatch")]).await;
    running.shutdown().await.expect("level probe shutdown");

    for panicked in [&http_panic, &ws_panic, &udp_panic, &dispatch_panic] {
        assert_panic_logged(panicked);
    }
    for rejected in [&ws_violation, &tcp_decode, &tcp_finished, &udp_client] {
        assert_eq!(rejected.level, Level::DEBUG, "{rejected:?}");
        assert_eq!(rejected.field("status"), Some("400"), "{rejected:?}");
    }
    assert_eq!(udp_internal.level, Level::ERROR, "{udp_internal:?}");
    let payloads = HOOK_PAYLOADS.lock().unwrap_or_else(PoisonError::into_inner);
    assert!(
        payloads
            .iter()
            .all(|payload| !payload.contains(PANIC_SENTINEL)),
        "handler panic payload reached the process panic hook: {payloads:?}"
    );
    let rendered = format!("{:?}", events.lock().unwrap());
    assert!(
        !rendered.contains(PANIC_SENTINEL),
        "tracing leaked the panic payload"
    );
}
