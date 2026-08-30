use kxed::prelude::*;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

const UID: &[u8] = b"event-boundary-user";
const TOPIC: &str = "event-boundary-topic";
static EVENT_HITS: AtomicUsize = AtomicUsize::new(0);

#[event]
#[derive(Clone)]
struct BoundaryEvent {
    payload: Vec<u8>,
}

#[on(BoundaryEvent)]
async fn observe(event: BoundaryEvent) {
    EVENT_HITS.store(event.payload.len(), Ordering::Release);
}

async fn tcp(mut socket: Tcp, context: ConnCtx) -> Result<(), AppErr> {
    context.bind(Uid(Bytes::from_static(UID)))?;
    context.join(TOPIC)?;
    socket.send_bytes(Bytes::from_static(b"ready"))?;
    while socket.recv().await?.is_some() {}
    Ok(())
}

fn event_with_postcard_len(target: usize) -> BoundaryEvent {
    for payload_len in target.saturating_sub(16)..=target {
        let event = BoundaryEvent {
            payload: vec![7_u8; payload_len],
        };
        if postcard::to_allocvec(&event).unwrap().len() == target {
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
async fn event_body_boundary_is_atomic_for_emit_push_and_broadcast() {
    EVENT_HITS.store(0, Ordering::Release);
    let exact = event_with_postcard_len(kxed::MAX_TCP_PAYLOAD);
    let oversized = event_with_postcard_len(kxed::MAX_TCP_PAYLOAD + 1);
    let running = App::new()
        .runtime_config(kxed::RuntimeConfig::ephemeral().expect("runtime config"))
        .http_bind("127.0.0.1:0".parse().unwrap())
        .tcp_bind("127.0.0.1:0".parse().unwrap())
        .udp_bind("127.0.0.1:0".parse().unwrap())
        .on_tcp(tcp)
        .events(|events| {
            events.register::<BoundaryEvent>();
        })
        .start()
        .await
        .expect("start");

    let mut stream = tokio::net::TcpStream::connect(running.tcp.unwrap())
        .await
        .expect("TCP connect");
    assert_eq!(read_frame(&mut stream).await, b"ready");
    let app = running.app_ctx();

    exact.clone().emit().expect("64KiB Event emit");
    tokio::time::timeout(Duration::from_secs(1), async {
        while EVENT_HITS.load(Ordering::Acquire) == 0 {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("Event handler");
    let hit = EVENT_HITS.load(Ordering::Acquire);
    assert_eq!(oversized.clone().emit(), Err(Reject::TooLarge));
    tokio::task::yield_now().await;
    assert_eq!(EVENT_HITS.load(Ordering::Acquire), hit);

    app.push(Uid(Bytes::from_static(UID)), exact.clone())
        .expect("64KiB Event push");
    assert_eq!(read_frame(&mut stream).await.len(), kxed::MAX_TCP_PAYLOAD);
    assert_eq!(
        app.push(Uid(Bytes::from_static(UID)), oversized.clone()),
        Err(Reject::TooLarge)
    );
    assert_no_frame(&mut stream).await;

    app.broadcast(TOPIC, exact).expect("64KiB Event broadcast");
    assert_eq!(read_frame(&mut stream).await.len(), kxed::MAX_TCP_PAYLOAD);
    assert_eq!(app.broadcast(TOPIC, oversized), Err(Reject::TooLarge));
    assert_no_frame(&mut stream).await;

    stream.shutdown().await.expect("TCP close");
    running.shutdown().await.expect("shutdown");
}
