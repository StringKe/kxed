//! Plain（非压缩）WebSocket 传输适配：直接复用 `kxed_runtime::http_drive`，强制 `accept_unmasked_frames = false`。

use super::MAX_WEBSOCKET_PAYLOAD;
use hyper::upgrade::Upgraded;
pub(crate) use kxed_runtime::http_drive::{
    PlainSink, PlainStream, map_error, split_plain_socket_with_limits,
};

pub(crate) async fn split_plain_socket(
    upgraded: Upgraded,
    max_payload: usize,
) -> (PlainSink, PlainStream) {
    let limit = max_payload.min(MAX_WEBSOCKET_PAYLOAD);
    split_plain_socket_with_limits(upgraded, limit, limit).await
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
