//! handler 在 `async move` 之前的同步段 panic 与 async 体内的 panic 同样收口：计数、只记源码位置，UDP 接收循环继续服务。

use kxed::net::{Tcp, TcpService, Udp, UdpService, Ws};
use kxed::prelude::*;
use std::collections::HashMap;
use std::fmt::Debug;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tracing::field::{Field, Visit};
use tracing::span::{Attributes, Id, Record};
use tracing::{Event, Metadata, Subscriber};

type Fields = HashMap<String, String>;

#[derive(Clone, Default)]
struct PanicEvents {
    events: Arc<Mutex<Vec<Fields>>>,
}

impl Subscriber for PanicEvents {
    fn enabled(&self, _metadata: &Metadata<'_>) -> bool {
        true
    }

    fn new_span(&self, _span: &Attributes<'_>) -> Id {
        Id::from_u64(1)
    }

    fn record(&self, _span: &Id, _values: &Record<'_>) {}

    fn record_follows_from(&self, _span: &Id, _follows: &Id) {}

    fn event(&self, event: &Event<'_>) {
        let mut fields = Fields::new();
        event.record(&mut FieldVisitor(&mut fields));
        if fields.get("category").map(String::as_str) == Some("panic") {
            self.events.lock().unwrap().push(fields);
        }
    }

    fn enter(&self, _span: &Id) {}

    fn exit(&self, _span: &Id) {}
}

struct FieldVisitor<'a>(&'a mut Fields);

impl Visit for FieldVisitor<'_> {
    fn record_str(&mut self, field: &Field, value: &str) {
        self.0.insert(field.name().to_string(), value.to_string());
    }

    fn record_debug(&mut self, field: &Field, value: &dyn Debug) {
        self.0
            .insert(field.name().to_string(), format!("{value:?}"));
    }
}

fn setup_fuse(protocol: &str) {
    panic!("{protocol} handler setup fuse");
}

async fn panic_event(events: &Arc<Mutex<Vec<Fields>>>, protocol: &str) -> Fields {
    tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, async {
        loop {
            let found = events
                .lock()
                .unwrap()
                .iter()
                .find(|fields| fields.get("protocol").map(String::as_str) == Some(protocol))
                .cloned();
            if let Some(fields) = found {
                return fields;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("{protocol} handler panic was not logged"))
}

async fn handler_panics(addr: std::net::SocketAddr) -> u64 {
    let mut stream = tokio::net::TcpStream::connect(addr).await.expect("connect");
    let request = format!("GET /metrics HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\n\r\n");
    stream.write_all(request.as_bytes()).await.expect("request");
    let mut response = String::new();
    stream
        .read_to_string(&mut response)
        .await
        .expect("response");
    response
        .lines()
        .find_map(|line| {
            line.strip_prefix("kxed_handler_panic_total ")?
                .trim()
                .parse()
                .ok()
        })
        .expect("kxed_handler_panic_total is exported")
}

// current_thread 运行时让全部 handler 任务与线程局部的 subscriber 在同一线程上执行。
#[tokio::test]
async fn a_panic_before_the_handler_future_is_caught_inside_the_handler_scope() {
    let subscriber = PanicEvents::default();
    let events = subscriber.events.clone();
    let _subscriber = tracing::subscriber::set_default(subscriber);
    kxed_core::testing::pin_callsite_interest();
    let running = App::new()
        .config(crate::ephemeral::config())
        .http_bind("127.0.0.1:0".parse().unwrap())
        .ws("/socket", |_socket: Ws| {
            setup_fuse("websocket");
            async { Ok::<(), AppErr>(()) }
        })
        .tcp(
            "main",
            TcpService::new(|_socket: Tcp| {
                setup_fuse("tcp");
                async { Ok::<(), AppErr>(()) }
            }),
        )
        .udp(
            "main",
            UdpService::new(|datagram: Udp| {
                if datagram.bytes().is_empty() {
                    setup_fuse("udp");
                }
                async move {
                    datagram.reply_bytes(datagram.bytes().clone())?;
                    Ok(())
                }
            }),
        )
        .start()
        .await
        .expect("start");

    let udp_target = running.udp_addr("main").expect("UDP listener");
    let udp = tokio::net::UdpSocket::bind("127.0.0.1:0")
        .await
        .expect("UDP client");
    udp.send_to(b"", udp_target)
        .await
        .expect("send empty datagram");
    let udp_panic = panic_event(&events, "udp").await;
    udp.send_to(b"ping", udp_target).await.expect("send ping");
    let mut echo = [0_u8; 16];
    let (length, _) =
        tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, udp.recv_from(&mut echo))
            .await
            .expect("the UDP receive loop must keep serving after a setup panic")
            .expect("echo");

    drop(
        tokio::net::TcpStream::connect(running.tcp_addr("main").expect("TCP listener"))
            .await
            .expect("TCP connect"),
    );
    let tcp_panic = panic_event(&events, "tcp").await;

    let ws_url = format!("ws://{}/socket", running.ws.expect("WebSocket listener"));
    let (_ws, _) = tokio_tungstenite::connect_async(ws_url)
        .await
        .expect("WebSocket connection");
    let ws_panic = panic_event(&events, "websocket").await;

    let panics = handler_panics(running.http).await;
    running.shutdown().await.expect("shutdown");

    assert_eq!(&echo[..length], b"ping");
    for fields in [udp_panic, tcp_panic, ws_panic] {
        let location = fields
            .get("location")
            .expect("the hook records the setup panic location");
        assert!(location.contains("handler_setup_panic.rs"), "{location}");
    }
    assert_eq!(panics, 3);
}
