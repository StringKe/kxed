use super::*;
use crate::protocol::connection::new_connection;
use crate::protocol::test_support::EventCount;
use crate::{boot_runtime, InternalFabricConfig, NodeCapabilities, Runtime};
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
    config.capabilities = NodeCapabilities::PUBLIC_CONNECTIONS;
    boot_runtime(config, 1, Duration::from_millis(1), None)
        .await
        .expect("runtime")
}

fn connection(runtime: &Arc<Runtime>, peer: EndingPeer) -> Tcp {
    let (ctx, _receiver) = new_connection(runtime);
    Tcp {
        read: Box::new(peer),
        buffer: BytesMut::new(),
        decoder: Box::new(LengthPrefixTcpFramer),
        max_frame_len: LengthPrefixTcpFramer.max_frame_len(),
        ctx,
        shutdown: runtime.shutdown_tx.subscribe(),
    }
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
    let peer = EndingPeer {
        received: None,
        end: Some(ErrorKind::OutOfMemory),
    };
    let mut tcp = connection(&runtime, peer);
    assert_eq!(
        receive(&mut tcp).await,
        Err(StatusCode::INTERNAL_SERVER_ERROR)
    );
    assert!(tcp.ctx.inner.termination.is_requested());
}
