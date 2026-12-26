//! 生产 HTTP/1 + WebSocket 升级驱动：`HyperService`、`split_plain_socket_with_limits`、`map_error` 与 `serve_http1_with_ws`。
//! 由 `kxed` 生产服务端与 `kxed-plugins` 集成测试共用，保证零副本与严格单向 crate 依赖。

use futures_util::{Sink, SinkExt, Stream, StreamExt};
use hyper::body::Incoming;
use hyper::upgrade::Upgraded;
use hyper_util::rt::TokioIo;
use kxed_core::http::middleware::BoxHttpService;
use kxed_core::http::ws::{
    CloseFrame, Utf8Bytes, WebSocket, WsError, WsMessage, WsUpgradeDriver, WsUpgradeSpawner,
};
use kxed_core::http::{Body, ConnectInfo, Response};
use std::convert::Infallible;
use std::future::Future;
use std::net::SocketAddr;
use std::pin::Pin;
use std::task::{Context, Poll};
use tokio_tungstenite::WebSocketStream;
use tungstenite::error::ProtocolError;
use tungstenite::protocol::frame::coding::CloseCode;
use tungstenite::protocol::{Role, WebSocketConfig};

/// WebSocket 读缓冲大小，与生产 `kxed::protocol::ws` 保持一致。
pub const WEBSOCKET_READ_BUFFER: usize = 8 * 1024;

/// 直接向 `hyper` 适配原生 [`BoxHttpService`] 并在每条连接上注入 [`ConnectInfo<SocketAddr>`] 与 [`WsUpgradeDriver`]。
#[derive(Clone)]
pub struct HyperService {
    service: BoxHttpService,
    peer: SocketAddr,
}

impl HyperService {
    pub fn new(service: BoxHttpService, peer: SocketAddr) -> Self {
        Self { service, peer }
    }
}

impl hyper::service::Service<hyper::Request<Incoming>> for HyperService {
    type Response = Response;
    type Error = Infallible;
    type Future = Pin<Box<dyn Future<Output = Result<Self::Response, Self::Error>> + Send>>;

    fn call(&self, req: hyper::Request<Incoming>) -> Self::Future {
        let mut req = req.map(Body::new);
        req.extensions_mut().insert(ConnectInfo(self.peer));
        req.extensions_mut()
            .insert(WsUpgradeDriver::from_extractor(extract_hyper_ws_upgrade));
        let service = self.service.clone();
        Box::pin(async move { Ok(service.call(req).await) })
    }
}

fn extract_hyper_ws_upgrade(
    extensions: &mut kxed_core::http::Extensions,
) -> Option<WsUpgradeSpawner> {
    let on_upgrade = extensions.remove::<hyper::upgrade::OnUpgrade>()?;
    Some(WsUpgradeSpawner::new(move |config, callback| {
        tokio::spawn(async move {
            let Ok(upgraded) = on_upgrade.await else {
                return;
            };
            let (sink, stream) = split_plain_socket_with_limits(
                upgraded,
                config.max_message_size,
                config.max_frame_size,
            )
            .await;
            let ws = WebSocket::new(
                Box::pin(sink.sink_map_err(map_error)),
                Box::pin(stream),
                config.selected_protocol,
            );
            callback(ws).await;
        });
    }))
}

#[cfg(any(test, feature = "testing"))]
pub mod testing {
    use super::{HyperService, TokioIo};
    use kxed_core::http::Router;
    use tokio::net::TcpListener;

    /// 在已绑定的 `TcpListener` 上以生产 `HyperService` + `with_upgrades()` 驱动 `Router`（支持完整 RFC 6455 WebSocket 升级）。
    pub async fn serve_http1_with_ws(listener: TcpListener, router: Router) -> std::io::Result<()> {
        let service = router.into_service();
        loop {
            let (stream, peer) = listener.accept().await?;
            let hyper_svc = HyperService::new(service.clone(), peer);
            tokio::spawn(async move {
                let _ = hyper::server::conn::http1::Builder::new()
                    .serve_connection(TokioIo::new(stream), hyper_svc)
                    .with_upgrades()
                    .await;
            });
        }
    }
}

/// 将 `hyper::upgrade::Upgraded` 适配为带消息/帧上限与 `accept_unmasked_frames = false` 的明文 WebSocket 读写半部。
pub async fn split_plain_socket_with_limits(
    upgraded: Upgraded,
    max_message_size: usize,
    max_frame_size: usize,
) -> (PlainSink, PlainStream) {
    let config = WebSocketConfig::default()
        .read_buffer_size(WEBSOCKET_READ_BUFFER)
        .max_message_size(Some(max_message_size))
        .max_frame_size(Some(max_frame_size))
        .accept_unmasked_frames(false);
    let ws =
        WebSocketStream::from_raw_socket(TokioIo::new(upgraded), Role::Server, Some(config)).await;
    let (sink, stream) = ws.split();
    (PlainSink(sink), PlainStream(stream))
}

type RawWs = WebSocketStream<TokioIo<Upgraded>>;

pub struct PlainSink(futures_util::stream::SplitSink<RawWs, tungstenite::Message>);

impl Sink<WsMessage> for PlainSink {
    type Error = tungstenite::Error;

    fn poll_ready(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Result<(), Self::Error>> {
        Pin::new(&mut self.0).poll_ready(cx)
    }

    fn start_send(mut self: Pin<&mut Self>, item: WsMessage) -> Result<(), Self::Error> {
        Pin::new(&mut self.0).start_send(to_tungstenite(item))
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Result<(), Self::Error>> {
        Pin::new(&mut self.0).poll_flush(cx)
    }

    fn poll_close(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Result<(), Self::Error>> {
        Pin::new(&mut self.0).poll_close(cx)
    }
}

pub struct PlainStream(futures_util::stream::SplitStream<RawWs>);

impl Stream for PlainStream {
    type Item = Result<WsMessage, WsError>;

    fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        loop {
            match Pin::new(&mut self.0).poll_next(cx) {
                Poll::Pending => return Poll::Pending,
                Poll::Ready(None) => return Poll::Ready(None),
                Poll::Ready(Some(Ok(msg))) => {
                    if let Some(mapped) = from_tungstenite(msg) {
                        return Poll::Ready(Some(Ok(mapped)));
                    }
                }
                Poll::Ready(Some(Err(err))) => return Poll::Ready(Some(Err(map_error(err)))),
            }
        }
    }
}

fn to_tungstenite_utf8(text: Utf8Bytes) -> tungstenite::Utf8Bytes {
    tungstenite::Utf8Bytes::try_from(text.into_bytes())
        .expect("kxed_core::http::ws::Utf8Bytes invariant: validated at construction")
}

fn from_tungstenite_utf8(text: tungstenite::Utf8Bytes) -> Utf8Bytes {
    Utf8Bytes::try_from(tungstenite::Bytes::from(text))
        .expect("tungstenite::Utf8Bytes invariant: validated by tungstenite")
}

fn to_tungstenite(msg: WsMessage) -> tungstenite::Message {
    match msg {
        WsMessage::Text(text) => tungstenite::Message::Text(to_tungstenite_utf8(text)),
        WsMessage::Binary(bytes) => tungstenite::Message::Binary(bytes),
        WsMessage::Ping(bytes) => tungstenite::Message::Ping(bytes),
        WsMessage::Pong(bytes) => tungstenite::Message::Pong(bytes),
        WsMessage::Close(frame) => {
            tungstenite::Message::Close(frame.map(|f| tungstenite::protocol::CloseFrame {
                code: CloseCode::from(f.code),
                reason: to_tungstenite_utf8(f.reason),
            }))
        }
    }
}

fn from_tungstenite(msg: tungstenite::Message) -> Option<WsMessage> {
    match msg {
        tungstenite::Message::Text(text) => Some(WsMessage::Text(from_tungstenite_utf8(text))),
        tungstenite::Message::Binary(bytes) => Some(WsMessage::Binary(bytes)),
        tungstenite::Message::Ping(bytes) => Some(WsMessage::Ping(bytes)),
        tungstenite::Message::Pong(bytes) => Some(WsMessage::Pong(bytes)),
        tungstenite::Message::Close(frame) => Some(WsMessage::Close(frame.map(|f| CloseFrame {
            code: u16::from(f.code),
            reason: from_tungstenite_utf8(f.reason),
        }))),
        tungstenite::Message::Frame(_) => None,
    }
}

pub fn map_error(err: tungstenite::Error) -> WsError {
    match err {
        tungstenite::Error::ConnectionClosed | tungstenite::Error::AlreadyClosed => WsError::Closed,
        tungstenite::Error::Protocol(ProtocolError::ResetWithoutClosingHandshake) => {
            WsError::ResetWithoutClosingHandshake
        }
        tungstenite::Error::Capacity(e) => WsError::Capacity(e.to_string()),
        tungstenite::Error::Protocol(e) => WsError::Protocol(e.to_string()),
        tungstenite::Error::Utf8(e) => WsError::Utf8(e),
        tungstenite::Error::Io(e) => WsError::Io(e),
        other => WsError::Other(other.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::{from_tungstenite, to_tungstenite};
    use kxed_core::http::ws::{Utf8Bytes, WsMessage};

    #[test]
    fn text_round_trip_between_ws_message_and_tungstenite_is_zero_copy() {
        let owned = String::from("zero-copy-ws-broadcast-frame");
        let ptr = owned.as_ptr();

        let ts_msg = to_tungstenite(WsMessage::Text(Utf8Bytes::from(owned)));
        let tungstenite::Message::Text(ts_text) = ts_msg else {
            panic!("expected tungstenite text");
        };
        assert_eq!(ts_text.as_str().as_ptr(), ptr);

        let back = from_tungstenite(tungstenite::Message::Text(ts_text)).expect("text message");
        let WsMessage::Text(back_text) = back else {
            panic!("expected WsMessage::Text");
        };
        assert_eq!(back_text.as_str().as_ptr(), ptr);
    }
}
