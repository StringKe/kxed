use kxed::prelude::*;
use std::collections::HashMap;
use std::fmt::Debug;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tracing::field::{Field, Visit};
use tracing::span::{Attributes, Id, Record};
use tracing::{Event, Metadata, Subscriber};

const APP_SENTINEL: &str = "private-app-error-sentinel";
const PANIC_SENTINEL: &str = "private-panic-sentinel";
const UID_SENTINEL: &[u8] = b"private-uid-sentinel";

#[derive(Clone, Debug)]
struct CapturedEvent {
    target: String,
    fields: HashMap<String, String>,
}

#[derive(Clone, Default)]
struct CaptureSubscriber {
    events: Arc<Mutex<Vec<CapturedEvent>>>,
}

impl Subscriber for CaptureSubscriber {
    fn enabled(&self, _metadata: &Metadata<'_>) -> bool {
        true
    }

    fn new_span(&self, _span: &Attributes<'_>) -> Id {
        Id::from_u64(1)
    }

    fn record(&self, _span: &Id, _values: &Record<'_>) {}

    fn record_follows_from(&self, _span: &Id, _follows: &Id) {}

    fn event(&self, event: &Event<'_>) {
        let mut fields = HashMap::new();
        event.record(&mut FieldVisitor(&mut fields));
        self.events.lock().unwrap().push(CapturedEvent {
            target: event.metadata().target().to_string(),
            fields,
        });
    }

    fn enter(&self, _span: &Id) {}

    fn exit(&self, _span: &Id) {}
}

struct FieldVisitor<'a>(&'a mut HashMap<String, String>);

impl Visit for FieldVisitor<'_> {
    fn record_u64(&mut self, field: &Field, value: u64) {
        self.0.insert(field.name().to_string(), value.to_string());
    }

    fn record_i64(&mut self, field: &Field, value: i64) {
        self.0.insert(field.name().to_string(), value.to_string());
    }

    fn record_str(&mut self, field: &Field, value: &str) {
        self.0.insert(field.name().to_string(), value.to_string());
    }

    fn record_debug(&mut self, field: &Field, value: &dyn Debug) {
        self.0
            .insert(field.name().to_string(), format!("{value:?}"));
    }
}

#[derive(Clone, Copy)]
struct SentinelFramer;

impl TcpDecoder for SentinelFramer {
    fn decode(&mut self, source: &mut BytesMut) -> Result<Option<Bytes>, AppErr> {
        if source.is_empty() {
            Ok(None)
        } else {
            Err(AppErr::new(
                kxed::axum::http::StatusCode::UNPROCESSABLE_ENTITY,
                APP_SENTINEL,
            ))
        }
    }
}

impl TcpFramer for SentinelFramer {
    fn max_frame_len(&self) -> usize {
        64
    }

    fn decoder(&self) -> Box<dyn TcpDecoder> {
        Box::new(*self)
    }

    fn encode(&self, _payload: &[u8], _destination: &mut BytesMut) -> Result<(), AppErr> {
        Err(AppErr::new(
            kxed::axum::http::StatusCode::UNPROCESSABLE_ENTITY,
            APP_SENTINEL,
        ))
    }
}

fn has_event(events: &[CapturedEvent], expected: &[(&str, &str)]) -> bool {
    events.iter().any(|event| {
        event.target.starts_with("kxed")
            && expected
                .iter()
                .all(|(key, value)| event.fields.get(*key).map(String::as_str) == Some(*value))
    })
}

async fn wait_for_event(events: &Arc<Mutex<Vec<CapturedEvent>>>, expected: &[(&str, &str)]) {
    // yield_now 自旋会把一个 worker 打满并与被测的 accept/handler/writer 抢同一组线程；
    // 通过的运行仍在毫秒级完成，长超时只在真失败时才等满。
    tokio::time::timeout(Duration::from_secs(30), async {
        loop {
            if has_event(&events.lock().unwrap(), expected) {
                return;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .expect("expected tracing event was not emitted");
}

async fn connect_tcp(target: std::net::SocketAddr) -> tokio::net::TcpStream {
    tokio::net::TcpStream::connect(target)
        .await
        .expect("TCP connection")
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn protocol_logs_redact_application_errors_and_panics() {
    let subscriber = CaptureSubscriber::default();
    let events = subscriber.events.clone();
    tracing::subscriber::set_global_default(subscriber).expect("install capture subscriber");
    let tcp_case = Arc::new(AtomicUsize::new(0));
    let runtime = kxed::RuntimeConfig::ephemeral().expect("runtime config");
    let running = App::new()
        .runtime_config(runtime)
        .http_bind("127.0.0.1:0".parse().unwrap())
        .tcp_bind("127.0.0.1:0".parse().unwrap())
        .udp_bind("127.0.0.1:0".parse().unwrap())
        .ws("/socket", |_socket, ctx| async move {
            ctx.bind(Uid(Bytes::from_static(UID_SENTINEL)))?;
            Err(AppErr::new(
                kxed::axum::http::StatusCode::IM_A_TEAPOT,
                APP_SENTINEL,
            ))
        })
        .tcp_framer(SentinelFramer)
        .on_tcp({
            let tcp_case = tcp_case.clone();
            move |mut socket, ctx| {
                let case = tcp_case.fetch_add(1, Ordering::SeqCst);
                async move {
                    match case {
                        0 => Err(AppErr::new(
                            kxed::axum::http::StatusCode::IM_A_TEAPOT,
                            APP_SENTINEL,
                        )),
                        1 => {
                            socket.recv().await?;
                            Ok(())
                        }
                        2 => {
                            socket.send_bytes(Bytes::from_static(b"encode"))?;
                            std::future::pending().await
                        }
                        _ => {
                            ctx.bind(Uid(Bytes::from_static(UID_SENTINEL)))?;
                            panic!("{PANIC_SENTINEL}")
                        }
                    }
                }
            }
        })
        .on_udp(|_packet, ctx| async move {
            ctx.bind(Uid(Bytes::from_static(UID_SENTINEL)))?;
            Err(AppErr::new(
                kxed::axum::http::StatusCode::IM_A_TEAPOT,
                APP_SENTINEL,
            ))
        })
        .start()
        .await
        .expect("start redaction probe");

    let ws_url = format!("ws://{}/socket", running.ws.expect("WebSocket listener"));
    let (mut ws, _) = tokio_tungstenite::connect_async(ws_url)
        .await
        .expect("WebSocket connection");
    let _ = ws.close(None).await;
    wait_for_event(
        &events,
        &[("protocol", "websocket"), ("handler", "connection")],
    )
    .await;

    let tcp_target = running.tcp.expect("TCP listener");
    drop(connect_tcp(tcp_target).await);
    wait_for_event(
        &events,
        &[
            ("protocol", "tcp"),
            ("handler", "connection"),
            ("status", "418"),
        ],
    )
    .await;
    assert!(
        events.lock().unwrap().iter().any(|event| {
            event.fields.get("protocol").map(String::as_str) == Some("tcp")
                && event.fields.get("status").map(String::as_str) == Some("418")
                && event.fields.get("request_id").is_some_and(|id| {
                    let parts: Vec<_> = id.split('-').collect();
                    parts.len() == 3
                        && parts
                            .iter()
                            .all(|part| part.chars().all(|c| c.is_ascii_hexdigit()))
                })
        }),
        "a protocol error log must name its connection"
    );

    let mut decode = connect_tcp(tcp_target).await;
    tokio::io::AsyncWriteExt::write_all(&mut decode, b"decode")
        .await
        .expect("send decoder probe");
    wait_for_event(&events, &[("handler", "framer"), ("lifecycle", "decode")]).await;

    let _encode = connect_tcp(tcp_target).await;
    wait_for_event(&events, &[("handler", "framer"), ("lifecycle", "encode")]).await;

    let udp = tokio::net::UdpSocket::bind("127.0.0.1:0")
        .await
        .expect("UDP client");
    udp.send_to(b"private-body-sentinel", running.udp.expect("UDP listener"))
        .await
        .expect("send UDP probe");
    wait_for_event(&events, &[("protocol", "udp"), ("handler", "datagram")]).await;

    drop(connect_tcp(tcp_target).await);
    wait_for_event(
        &events,
        &[
            ("category", "panic"),
            ("protocol", "tcp"),
            ("handler", "connection"),
        ],
    )
    .await;

    running.shutdown().await.expect("redaction probe shutdown");
    let events = events.lock().unwrap();
    let protocol_events = events
        .iter()
        .filter(|event| {
            event.target.starts_with("kxed")
                && event
                    .fields
                    .get("protocol")
                    .is_some_and(|value| matches!(value.as_str(), "websocket" | "tcp" | "udp"))
        })
        .collect::<Vec<_>>();
    assert!(protocol_events.len() >= 7);
    for event in protocol_events {
        assert!(event.fields.keys().all(|field| matches!(
            field.as_str(),
            "message"
                | "category"
                | "status"
                | "handler"
                | "protocol"
                | "lifecycle"
                | "location"
                | "request_id"
        )));
    }
    let rendered = format!("{events:?}");
    for secret in [
        APP_SENTINEL,
        PANIC_SENTINEL,
        std::str::from_utf8(UID_SENTINEL).unwrap(),
        "private-body-sentinel",
    ] {
        assert!(
            !rendered.contains(secret),
            "captured tracing leaked {secret}"
        );
    }
}
