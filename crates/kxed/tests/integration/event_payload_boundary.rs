use kxed::error::Reject;
use kxed::event::Event;
use kxed::net::{Tcp, TcpService, Uid};
use kxed::prelude::*;
use kxed::presence::{BroadcastError, PushError};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

const UID: &[u8] = b"event-boundary-user";
const TOPIC: &str = "event-boundary-topic";
static EVENT_HITS: AtomicUsize = AtomicUsize::new(0);

/// 跨进程 Event 帧的 name 信封占同一个帧预算，`emit` 的 body 上限因此收窄为
/// `MAX_TCP_PAYLOAD - 8 - name.len()`；push 与 broadcast 的 codec id 在 Fabric header 上，
/// 不占 payload，仍携带完整 `MAX_TCP_PAYLOAD` body。
const EVENT_ENVELOPE_HEAD: usize = 8;

#[event]
#[derive(Clone)]
struct BoundaryEvent {
    payload: Vec<u8>,
}

#[on(BoundaryEvent)]
async fn observe(event: BoundaryEvent) {
    EVENT_HITS.store(event.payload.len(), Ordering::Release);
}

async fn tcp(mut socket: Tcp) -> Result<(), AppErr> {
    socket.bind(Uid(Bytes::from_static(UID)))?;
    socket.join(TOPIC)?;
    socket.send_bytes(Bytes::from_static(b"ready"))?;
    while socket.recv().await?.is_some() {}
    Ok(())
}

fn event_with_encoded_len(target: usize) -> BoundaryEvent {
    for payload_len in target.saturating_sub(16)..=target {
        let event = BoundaryEvent {
            payload: vec![7_u8; payload_len],
        };
        let mut encoded = Vec::new();
        ciborium::ser::into_writer(&event, &mut encoded).unwrap();
        if encoded.len() == target {
            return event;
        }
    }
    panic!("no BoundaryEvent encoding has length {target}");
}

async fn read_frame(stream: &mut tokio::net::TcpStream) -> Vec<u8> {
    let length = stream.read_u32_le().await.expect("frame length") as usize;
    let mut body = vec![0_u8; length];
    stream.read_exact(&mut body).await.expect("frame body");
    body
}

async fn assert_no_frame(stream: &mut tokio::net::TcpStream) {
    let result = tokio::time::timeout(Duration::from_millis(50), stream.read_u32_le()).await;
    assert!(result.is_err(), "oversized Event reached the connection");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn event_body_boundaries_are_enforced_before_fanout_for_emit_push_and_broadcast() {
    EVENT_HITS.store(0, Ordering::Release);
    let exact = event_with_encoded_len(kxed::limits::MAX_TCP_PAYLOAD);
    let oversized = event_with_encoded_len(kxed::limits::MAX_TCP_PAYLOAD + 1);
    let emit_limit =
        kxed::limits::MAX_TCP_PAYLOAD - EVENT_ENVELOPE_HEAD - <BoundaryEvent as Event>::NAME.len();
    let emit_exact = event_with_encoded_len(emit_limit);
    let emit_oversized = event_with_encoded_len(emit_limit + 1);
    let running = App::new()
        .config(crate::ephemeral::config())
        .http_bind("127.0.0.1:0".parse().unwrap())
        .tcp("main", TcpService::new(tcp))
        .start()
        .await
        .expect("start");

    let mut stream = tokio::net::TcpStream::connect(running.tcp_addr("main").unwrap())
        .await
        .expect("TCP connect");
    assert_eq!(read_frame(&mut stream).await, b"ready");
    let app = running.app().clone();

    app.emit(emit_exact).await.expect("满额 Event emit");
    tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, async {
        while EVENT_HITS.load(Ordering::Acquire) == 0 {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .expect("Event handler");
    let hit = EVENT_HITS.load(Ordering::Acquire);
    for oversized in [
        app.emit(emit_oversized).await,
        app.emit(exact.clone()).await,
    ] {
        let error = oversized.expect_err("oversized Event emit");
        assert_eq!(error.reject(), Some(Reject::TooLarge), "{error:?}");
    }
    tokio::task::yield_now().await;
    assert_eq!(EVENT_HITS.load(Ordering::Acquire), hit);

    app.push(Uid(Bytes::from_static(UID)), exact.clone())
        .await
        .expect("64KiB Event push");
    assert_eq!(
        read_frame(&mut stream).await.len(),
        kxed::limits::MAX_TCP_PAYLOAD
    );
    assert_eq!(
        app.push(Uid(Bytes::from_static(UID)), oversized.clone())
            .await,
        Err(PushError::Rejected(Reject::TooLarge))
    );
    assert_no_frame(&mut stream).await;

    app.broadcast(TOPIC, exact)
        .await
        .expect("64KiB Event broadcast");
    assert_eq!(
        read_frame(&mut stream).await.len(),
        kxed::limits::MAX_TCP_PAYLOAD
    );
    assert_eq!(
        app.broadcast(TOPIC, oversized).await,
        Err(BroadcastError::Rejected(Reject::TooLarge))
    );
    assert_no_frame(&mut stream).await;

    stream.shutdown().await.expect("TCP close");
    running.shutdown().await.expect("shutdown");
}
