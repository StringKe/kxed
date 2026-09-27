//! 停机时挂着一条不结束的流式响应（SSE、long-poll），HTTP 连接的 graceful 等待只能占
//! Transport 自己的切片，Resident 的 `deactivate` 仍要在同一窗口内跑到。

use kxed::{
    App, DeactivateReason, Resident, ResidentCtx, ResidentFuture, ResidentId, ResidentService,
    RuntimeConfig,
};
use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

static STREAM_ENTERED: AtomicUsize = AtomicUsize::new(0);
static DEACTIVATED: Mutex<Option<DeactivateReason>> = Mutex::new(None);

#[derive(Clone, Debug, Serialize, Deserialize)]
struct Unit;

struct Ledger;

#[kxed::resident(
    namespace = "kxed.tests.http-shutdown-resident",
    call = Unit,
    reply = Unit,
    error = String,
    max_call = 64,
    max_reply = 64,
    idle = "0s",
    version = 1,
)]
impl Resident for Ledger {
    fn activate(_ctx: ResidentCtx) -> ResidentFuture<'static, Result<Self, String>> {
        Box::pin(async { Ok(Self) })
    }

    fn handle<'a>(
        &'a mut self,
        _: Unit,
        _: &'a ResidentCtx,
    ) -> ResidentFuture<'a, Result<Unit, String>> {
        Box::pin(async { Ok(Unit) })
    }

    fn deactivate<'a>(&'a mut self, reason: DeactivateReason) -> ResidentFuture<'a, ()> {
        Box::pin(async move {
            *DEACTIVATED.lock().unwrap() = Some(reason);
        })
    }
}

/// 先吐一个 chunk 让客户端确认响应已开始，之后永不结束。
fn endless_events() -> kxed::axum::body::Body {
    let first = futures_util::stream::once(async {
        Ok::<_, std::io::Error>(bytes::Bytes::from_static(b"data: ready\n\n"))
    });
    kxed::axum::body::Body::from_stream(futures_util::StreamExt::chain(
        first,
        futures_util::stream::pending(),
    ))
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_endless_http_response_does_not_starve_resident_deactivate() {
    let running = App::new()
        .runtime_config(RuntimeConfig::ephemeral().expect("runtime config"))
        .http_bind("127.0.0.1:0".parse().unwrap())
        .routes(|router| {
            router.get("/events", || async {
                STREAM_ENTERED.fetch_add(1, Ordering::Release);
                endless_events()
            });
        })
        .start()
        .await
        .expect("start");
    let service = running
        .state::<ResidentService>()
        .expect("resident service");
    service
        .of::<Ledger>(ResidentId::new("ledger").unwrap())
        .call(Unit)
        .await
        .expect("activate the resident");
    assert_eq!(service.active(), 1);

    let addr = running.http;
    let mut client = tokio::net::TcpStream::connect(addr).await.expect("connect");
    let request = format!("GET /events HTTP/1.1\r\nHost: {addr}\r\n\r\n");
    client.write_all(request.as_bytes()).await.expect("request");
    let mut received = Vec::new();
    tokio::time::timeout(Duration::from_secs(5), async {
        let mut chunk = [0_u8; 512];
        while !String::from_utf8_lossy(&received).contains("data: ready") {
            let read = client.read(&mut chunk).await.expect("read");
            assert!(read > 0, "the stream closed before its first event");
            received.extend_from_slice(&chunk[..read]);
        }
    })
    .await
    .expect("first event");
    assert_eq!(STREAM_ENTERED.load(Ordering::Acquire), 1);

    let started = Instant::now();
    let shutdown = tokio::time::timeout(Duration::from_secs(20), running.shutdown())
        .await
        .expect("shutdown returns");
    let elapsed = started.elapsed();

    assert_eq!(
        *DEACTIVATED.lock().unwrap(),
        Some(DeactivateReason::Shutdown),
        "the endless response consumed the Resident drain budget; shutdown={shutdown:?}"
    );
    assert_eq!(service.active(), 0);
    assert!(
        elapsed < Duration::from_secs(8),
        "HTTP drain waited {elapsed:?}, close to the whole shutdown window"
    );
    let error = shutdown.expect_err("the cut-off response is reported");
    let message = error.to_string();
    assert!(
        message.contains("HTTP connection drain slice elapsed; cancelled 1 open connection(s)"),
        "{message}"
    );
    assert!(
        !message.contains("exceeded the shutdown deadline"),
        "{message}"
    );
    assert!(!message.contains("resident drain"), "{message}");
}
