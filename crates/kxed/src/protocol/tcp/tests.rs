use super::*;
use crate::protocol::connection::new_connection;
use crate::protocol::support::EventCount;
use crate::runtime::{boot_runtime, ConnectionProtocol, Runtime, TcpFn};
use kxed_runtime::fabric::{FabricSettings as InternalFabricConfig, ProcessCapabilities};
use std::io::ErrorKind;
use std::pin::Pin;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::task::{Context, Poll};
use std::time::Duration;
use tokio::io::ReadBuf;
use tracing::Level;

/// 先交出 `received`，随后以 `end` 结束：`None` 是 FIN，`Some(kind)` 是读错误。
struct EndingPeer {
    received: Option<&'static [u8]>,
    end: Option<ErrorKind>,
}

impl AsyncRead for EndingPeer {
    fn poll_read(
        mut self: Pin<&mut Self>,
        _: &mut Context<'_>,
        buffer: &mut ReadBuf<'_>,
    ) -> Poll<std::io::Result<()>> {
        if let Some(received) = self.received.take() {
            buffer.put_slice(received);
            return Poll::Ready(Ok(()));
        }
        Poll::Ready(self.end.map_or(Ok(()), |kind| Err(kind.into())))
    }
}

async fn test_runtime() -> Arc<Runtime> {
    let mut config = InternalFabricConfig::with_ephemeral_ports().expect("config");
    config.capabilities = ProcessCapabilities::PUBLIC_CONNECTIONS;
    boot_runtime(config, 1, Duration::from_millis(1), None)
        .await
        .expect("runtime")
}

fn connection(runtime: &Arc<Runtime>, peer: EndingPeer) -> Tcp {
    let timeouts = TcpReadTimeouts {
        first_frame: Duration::from_secs(60),
        read_idle: Duration::from_secs(60),
    };
    connection_with(runtime, Box::new(peer), timeouts)
}

fn connection_with(
    runtime: &Arc<Runtime>,
    peer: Box<dyn AsyncRead + Send + Unpin>,
    timeouts: TcpReadTimeouts,
) -> Tcp {
    let (ctx, _receiver) = new_connection(runtime);
    Tcp::new(
        peer,
        Box::new(LengthPrefix),
        service::DEFAULT_MAX_FRAME_LEN,
        ctx,
        runtime.shutdown_tx.subscribe(),
        timeouts,
        None,
    )
}

/// 先交出 `received`，随后持续挂起读端并保持连接不断开。
struct StallingPeer(Option<&'static [u8]>);

impl AsyncRead for StallingPeer {
    fn poll_read(
        mut self: Pin<&mut Self>,
        _: &mut Context<'_>,
        buffer: &mut ReadBuf<'_>,
    ) -> Poll<std::io::Result<()>> {
        match self.0.take() {
            Some(received) => {
                buffer.put_slice(received);
                Poll::Ready(Ok(()))
            }
            None => Poll::Pending,
        }
    }
}

const SHORT: Duration = Duration::from_millis(50);

#[tokio::test]
async fn a_peer_that_never_sends_a_frame_is_closed_at_the_first_frame_deadline() {
    let runtime = test_runtime().await;
    let timeouts = TcpReadTimeouts {
        first_frame: SHORT,
        read_idle: Duration::from_secs(60),
    };
    let mut tcp = connection_with(&runtime, Box::new(StallingPeer(Some(&[3, 0]))), timeouts);
    let received = tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, receive(&mut tcp)).await;
    assert_eq!(received.expect("first-frame deadline"), Ok(None));
    assert!(tcp.ctx.inner.termination.is_requested());
    runtime.shutdown().await.expect("shutdown");
}

#[tokio::test]
async fn a_peer_that_goes_silent_after_a_frame_is_closed_at_the_read_idle_deadline() {
    let runtime = test_runtime().await;
    let timeouts = TcpReadTimeouts {
        first_frame: Duration::from_secs(60),
        read_idle: SHORT,
    };
    let peer = StallingPeer(Some(&[1, 0, 0, 0, b'x']));
    let mut tcp = connection_with(&runtime, Box::new(peer), timeouts);
    assert_eq!(receive(&mut tcp).await, Ok(Some(Bytes::from_static(b"x"))));
    let received = tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, receive(&mut tcp)).await;
    assert_eq!(received.expect("read-idle deadline"), Ok(None));
    assert!(tcp.ctx.inner.termination.is_requested());
    runtime.shutdown().await.expect("shutdown");
}

async fn receive(tcp: &mut Tcp) -> std::result::Result<Option<Bytes>, StatusCode> {
    tcp.recv().await.map_err(|error| error.status())
}

const DEPARTURES: [ErrorKind; 9] = [
    ErrorKind::TimedOut,
    ErrorKind::HostUnreachable,
    ErrorKind::NetworkUnreachable,
    ErrorKind::NetworkDown,
    ErrorKind::NotConnected,
    ErrorKind::ConnectionReset,
    ErrorKind::ConnectionAborted,
    ErrorKind::BrokenPipe,
    ErrorKind::UnexpectedEof,
];

#[tokio::test]
async fn a_vanished_peer_ends_recv_as_a_departure_without_an_error_log() {
    let runtime = test_runtime().await;
    let (subscriber, errors) = EventCount::at(Level::ERROR);
    let _subscriber = tracing::subscriber::set_default(subscriber);
    kxed_core::testing::pin_callsite_interest();
    for kind in DEPARTURES {
        let peer = EndingPeer {
            received: Some(b"\x05\x00\x00\x00hello"),
            end: Some(kind),
        };
        let mut tcp = connection(&runtime, peer);
        let hello = Bytes::from_static(b"hello");
        assert_eq!(receive(&mut tcp).await, Ok(Some(hello)), "{kind:?}");
        assert_eq!(receive(&mut tcp).await, Ok(None), "{kind:?}");
        assert!(tcp.ctx.inner.termination.is_requested(), "{kind:?}");
    }
    assert_eq!(errors.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn a_partial_frame_is_rejected_alike_whatever_way_the_peer_left() {
    let runtime = test_runtime().await;
    let (subscriber, errors) = EventCount::at(Level::ERROR);
    let _subscriber = tracing::subscriber::set_default(subscriber);
    kxed_core::testing::pin_callsite_interest();
    for end in std::iter::once(None).chain(DEPARTURES.map(Some)) {
        let peer = EndingPeer {
            received: Some(b"\x05\x00\x00\x00he"),
            end,
        };
        let mut tcp = connection(&runtime, peer);
        assert_eq!(
            receive(&mut tcp).await,
            Err(StatusCode::BAD_REQUEST),
            "{end:?}"
        );
        assert!(tcp.ctx.inner.termination.is_requested(), "{end:?}");
    }
    assert_eq!(errors.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn a_local_read_failure_stays_a_server_error() {
    let runtime = test_runtime().await;
    let (subscriber, errors) = EventCount::at(Level::ERROR);
    let _subscriber = tracing::subscriber::set_default(subscriber);
    kxed_core::testing::pin_callsite_interest();
    let peer = EndingPeer {
        received: None,
        end: Some(ErrorKind::OutOfMemory),
    };
    let mut tcp = connection(&runtime, peer);
    let error = tcp.recv().await.expect_err("a local read failure");
    assert_eq!(error.status(), StatusCode::INTERNAL_SERVER_ERROR);
    assert_eq!(error.to_string(), "internal error");
    assert_eq!(errors.load(Ordering::SeqCst), 1);
    assert!(tcp.ctx.inner.termination.is_requested());
}

struct CountingFramer(Arc<std::sync::atomic::AtomicUsize>);

struct PrefixEncoder;

impl TcpEncoder for PrefixEncoder {
    fn encode(
        &mut self,
        payload: Bytes,
        destination: &mut bytes::BytesMut,
    ) -> std::result::Result<(), crate::AppErr> {
        codec::encode_frame(&payload, destination).map_err(crate::AppErr::internal)
    }
}

impl TcpFramer for CountingFramer {
    fn decoder(&self) -> Box<dyn TcpDecoder> {
        self.0.fetch_add(1, Ordering::SeqCst);
        Box::new(LengthPrefix)
    }

    fn encoder(&self) -> Box<dyn TcpEncoder> {
        Box::new(PrefixEncoder)
    }
}

fn service(handler: TcpFn, framer: Option<Arc<dyn TcpFramer>>) -> TcpService {
    TcpService {
        handler,
        framer,
        max_frame_len: service::DEFAULT_MAX_FRAME_LEN,
        bind: None,
    }
}

/// 过载时的连接在准入处被拒，用户 codec 工厂不能为它们白白执行。
#[tokio::test]
async fn a_connection_refused_by_admission_never_builds_a_codec() {
    let runtime = test_runtime().await;
    runtime.ready.store(true, Ordering::Release);
    let held = (0..runtime.connection_capacity)
        .map(|_| runtime.try_admit_connection(ConnectionProtocol::Tcp, None))
        .collect::<std::result::Result<Vec<_>, _>>()
        .expect("fill the connection budget");
    let built = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let handler: TcpFn = Arc::new(|_| Box::pin(async { Ok(()) }));
    let accept = spawn_tcp_accept(
        listener,
        service(handler, Some(Arc::new(CountingFramer(built.clone())))),
        None,
        runtime.clone(),
    );
    let _client = tokio::net::TcpStream::connect(address).await.unwrap();
    tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, async {
        while !runtime
            .render_metrics()
            .contains("kxed_connection_admission_reject_total{protocol=\"tcp\",reason=\"busy\"} 1")
        {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("the refused connection is counted");
    accept.abort();
    drop(held);

    assert_eq!(built.load(Ordering::SeqCst), 0);
}

type SpawnedRecv = tokio::task::JoinHandle<std::result::Result<Option<Bytes>, StatusCode>>;

#[tokio::test]
async fn a_tcp_moved_into_a_spawned_task_stops_reading_once_the_connection_closes() {
    let runtime = test_runtime().await;
    runtime.ready.store(true, Ordering::Release);
    let (handed_tx, mut handed) = tokio::sync::mpsc::unbounded_channel::<(ConnCtx, SpawnedRecv)>();
    let handler: TcpFn = Arc::new(move |mut tcp: Tcp| {
        let handed_tx = handed_tx.clone();
        Box::pin(async move {
            let ctx = tcp.ctx.clone();
            let reading = tokio::spawn(async move { receive(&mut tcp).await });
            let _ = handed_tx.send((ctx, reading));
            std::future::pending::<()>().await;
            Ok(())
        })
    });
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let accept = spawn_tcp_accept(listener, service(handler, None), None, runtime.clone());
    let mut client = tokio::net::TcpStream::connect(address).await.unwrap();
    let (ctx, reading) = tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, handed.recv())
        .await
        .expect("the handler hands over its spawned recv")
        .expect("handler is running");

    ctx.close().expect("close");

    let received = tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, reading)
        .await
        .expect("recv in the spawned task returns once the connection terminates")
        .expect("the spawned task finishes");
    assert_eq!(received, Ok(None));
    let mut buffer = [0u8; 1];
    let read = tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, client.read(&mut buffer))
        .await
        .expect("the peer reads EOF")
        .expect("read");
    assert_eq!(read, 0);
    accept.abort();
}
