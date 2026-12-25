//! Plain（非压缩）WebSocket 传输适配：直连 `tokio-tungstenite 0.30`，强制 `accept_unmasked_frames = false`。

use super::{MAX_WEBSOCKET_PAYLOAD, WEBSOCKET_READ_BUFFER};
use futures_util::{Sink, Stream, StreamExt};
use hyper::upgrade::Upgraded;
use hyper_util::rt::TokioIo;
use kxed_core::http::ws::{CloseFrame, Utf8Bytes, WsError, WsMessage};
use std::pin::Pin;
use std::task::{Context, Poll};
use tokio_tungstenite::WebSocketStream;
use tungstenite::error::ProtocolError;
use tungstenite::protocol::frame::coding::CloseCode;
use tungstenite::protocol::{Role, WebSocketConfig};

pub(crate) async fn split_plain_socket(
    upgraded: Upgraded,
    max_payload: usize,
) -> (PlainSink, PlainStream) {
    let limit = max_payload.min(MAX_WEBSOCKET_PAYLOAD);
    split_plain_socket_with_limits(upgraded, limit, limit).await
}

pub(crate) async fn split_plain_socket_with_limits(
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

pub(crate) struct PlainSink(futures_util::stream::SplitSink<RawWs, tungstenite::Message>);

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

pub(crate) struct PlainStream(futures_util::stream::SplitStream<RawWs>);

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

fn to_tungstenite(msg: WsMessage) -> tungstenite::Message {
    match msg {
        WsMessage::Text(text) => {
            tungstenite::Message::Text(tungstenite::Utf8Bytes::from(text.as_str()))
        }
        WsMessage::Binary(bytes) => tungstenite::Message::Binary(bytes),
        WsMessage::Ping(bytes) => tungstenite::Message::Ping(bytes),
        WsMessage::Pong(bytes) => tungstenite::Message::Pong(bytes),
        WsMessage::Close(frame) => {
            tungstenite::Message::Close(frame.map(|f| tungstenite::protocol::CloseFrame {
                code: CloseCode::from(f.code),
                reason: tungstenite::Utf8Bytes::from(f.reason.as_str()),
            }))
        }
    }
}

fn from_tungstenite(msg: tungstenite::Message) -> Option<WsMessage> {
    match msg {
        tungstenite::Message::Text(text) => {
            Some(WsMessage::Text(Utf8Bytes::from(text.as_str().to_owned())))
        }
        tungstenite::Message::Binary(bytes) => Some(WsMessage::Binary(bytes)),
        tungstenite::Message::Ping(bytes) => Some(WsMessage::Ping(bytes)),
        tungstenite::Message::Pong(bytes) => Some(WsMessage::Pong(bytes)),
        tungstenite::Message::Close(frame) => Some(WsMessage::Close(frame.map(|f| CloseFrame {
            code: u16::from(f.code),
            reason: Utf8Bytes::from(f.reason.as_str().to_owned()),
        }))),
        tungstenite::Message::Frame(_) => None,
    }
}

pub(crate) fn map_error(err: tungstenite::Error) -> WsError {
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
    use super::map_error;
    use kxed_core::http::StatusCode;
    use kxed_core::http::ws::WsError;
    use tungstenite::error::{CapacityError, ProtocolError};

    #[test]
    fn map_error_covers_every_tungstenite_error_category() {
        let closed = map_error(tungstenite::Error::ConnectionClosed);
        assert!(matches!(closed, WsError::Closed));
        assert!(closed.is_peer_departure());

        let already_closed = map_error(tungstenite::Error::AlreadyClosed);
        assert!(matches!(already_closed, WsError::Closed));
        assert!(already_closed.is_peer_departure());

        let reset = map_error(tungstenite::Error::Protocol(
            ProtocolError::ResetWithoutClosingHandshake,
        ));
        assert!(matches!(reset, WsError::ResetWithoutClosingHandshake));
        assert!(reset.is_peer_departure());

        let capacity = map_error(tungstenite::Error::Capacity(
            CapacityError::MessageTooLong {
                size: 128,
                max_size: 64,
            },
        ));
        assert!(matches!(capacity, WsError::Capacity(ref msg) if !msg.is_empty()));
        assert!(capacity.is_message_too_big());
        assert_eq!(capacity.status_code(), StatusCode::BAD_REQUEST);

        let protocol = map_error(tungstenite::Error::Protocol(
            ProtocolError::UnmaskedFrameFromClient,
        ));
        assert!(matches!(protocol, WsError::Protocol(ref msg) if !msg.is_empty()));
        assert_eq!(protocol.status_code(), StatusCode::BAD_REQUEST);

        let utf8 = map_error(tungstenite::Error::Utf8("bad utf-8".to_owned()));
        assert!(matches!(utf8, WsError::Utf8(ref msg) if msg == "bad utf-8"));
        assert_eq!(utf8.status_code(), StatusCode::BAD_REQUEST);

        let io = map_error(tungstenite::Error::Io(std::io::Error::new(
            std::io::ErrorKind::ConnectionReset,
            "peer reset",
        )));
        assert!(matches!(
            io,
            WsError::Io(ref err) if err.kind() == std::io::ErrorKind::ConnectionReset
        ));
        assert!(io.is_peer_departure());

        let other = map_error(tungstenite::Error::AttackAttempt);
        assert!(matches!(other, WsError::Other(ref msg) if !msg.is_empty()));
        assert_eq!(other.status_code(), StatusCode::INTERNAL_SERVER_ERROR);
    }
}
