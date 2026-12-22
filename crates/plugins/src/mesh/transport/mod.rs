mod dial;
mod tls;

#[cfg(test)]
pub(crate) use dial::dial_outbound;
pub(crate) use dial::dial_outbound_addr;
pub(crate) use tls::{build_tls_client_config, build_tls_server_config, validate_tls_ca_pem};

use crate::mesh::error::MeshError;
use bytes::Bytes;
use futures_util::stream::{SplitSink, SplitStream};
use futures_util::{SinkExt, StreamExt};
use std::fmt;
use std::io;
use std::pin::Pin;
use std::task::{Context, Poll};
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio::net::TcpStream;
use tokio_tungstenite::tungstenite::error::{CapacityError, Error as WsError};
use tokio_tungstenite::tungstenite::protocol::WebSocketConfig;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::WebSocketStream;

/// 统一的 Mesh 底层 TCP / 客户端 TLS / 服务端 TLS 传输流。
pub(crate) enum MeshStreamIo {
    Plain(TcpStream),
    ClientTls(Box<tokio_rustls::client::TlsStream<TcpStream>>),
    ServerTls(Box<tokio_rustls::server::TlsStream<TcpStream>>),
}

impl fmt::Debug for MeshStreamIo {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Plain(stream) => f
                .debug_tuple("MeshStreamIo::Plain")
                .field(&stream.peer_addr().ok())
                .finish(),
            Self::ClientTls(stream) => f
                .debug_tuple("MeshStreamIo::ClientTls")
                .field(&stream.get_ref().0.peer_addr().ok())
                .finish(),
            Self::ServerTls(stream) => f
                .debug_tuple("MeshStreamIo::ServerTls")
                .field(&stream.get_ref().0.peer_addr().ok())
                .finish(),
        }
    }
}

impl AsyncRead for MeshStreamIo {
    fn poll_read(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        match self.get_mut() {
            Self::Plain(stream) => Pin::new(stream).poll_read(cx, buf),
            Self::ClientTls(stream) => Pin::new(stream.as_mut()).poll_read(cx, buf),
            Self::ServerTls(stream) => Pin::new(stream.as_mut()).poll_read(cx, buf),
        }
    }
}

impl AsyncWrite for MeshStreamIo {
    fn poll_write(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        match self.get_mut() {
            Self::Plain(stream) => Pin::new(stream).poll_write(cx, buf),
            Self::ClientTls(stream) => Pin::new(stream.as_mut()).poll_write(cx, buf),
            Self::ServerTls(stream) => Pin::new(stream.as_mut()).poll_write(cx, buf),
        }
    }

    fn poll_flush(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        match self.get_mut() {
            Self::Plain(stream) => Pin::new(stream).poll_flush(cx),
            Self::ClientTls(stream) => Pin::new(stream.as_mut()).poll_flush(cx),
            Self::ServerTls(stream) => Pin::new(stream.as_mut()).poll_flush(cx),
        }
    }

    fn poll_shutdown(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        match self.get_mut() {
            Self::Plain(stream) => Pin::new(stream).poll_shutdown(cx),
            Self::ClientTls(stream) => Pin::new(stream.as_mut()).poll_shutdown(cx),
            Self::ServerTls(stream) => Pin::new(stream.as_mut()).poll_shutdown(cx),
        }
    }
}

type MeshWs = WebSocketStream<MeshStreamIo>;

/// 统一接听端与拨号端的 WebSocket 读半部。
pub(crate) struct TransportReader(SplitStream<MeshWs>);

/// 统一接听端与拨号端的 WebSocket 写半部。
pub(crate) struct TransportWriter(SplitSink<MeshWs, Message>);

/// 将已完成握手的 `WebSocketStream<MeshStreamIo>` 拆分为统一读写半部。
pub(crate) fn split_ws(
    stream: WebSocketStream<MeshStreamIo>,
) -> (TransportReader, TransportWriter) {
    let (sink, reader) = stream.split();
    (TransportReader(reader), TransportWriter(sink))
}

/// 构造按 `max_frame_bytes` 约束消息与单帧上限的 WebSocket 协议配置。
pub(crate) fn ws_config(max_frame_bytes: usize) -> WebSocketConfig {
    WebSocketConfig::default()
        .max_message_size(Some(max_frame_bytes))
        .max_frame_size(Some(max_frame_bytes))
}

impl TransportReader {
    /// 读取下一条二进制帧；对端正常关闭返回 `Ok(None)`，超限帧映射为 `MeshError::FrameTooLarge`。
    pub(crate) async fn recv_binary(&mut self) -> Result<Option<Vec<u8>>, MeshError> {
        loop {
            match self.0.next().await {
                Some(Ok(Message::Binary(bytes))) => return Ok(Some(bytes.to_vec())),
                Some(Ok(Message::Ping(_) | Message::Pong(_) | Message::Frame(_))) => continue,
                Some(Ok(Message::Close(_))) | None => return Ok(None),
                Some(Ok(Message::Text(_))) => {
                    return Err(MeshError::Protocol {
                        message: "mesh expects binary WebSocket frames".to_owned(),
                    });
                }
                Some(Err(WsError::Capacity(CapacityError::MessageTooLong { size, max_size }))) => {
                    return Err(MeshError::FrameTooLarge {
                        size,
                        limit: max_size,
                    });
                }
                Some(Err(err)) => {
                    return Err(MeshError::ConnectionLost {
                        peer: "mesh".to_owned(),
                        reason: err.to_string(),
                    });
                }
            }
        }
    }
}

impl TransportWriter {
    /// 写入一条二进制帧。
    pub(crate) async fn send_binary(&mut self, bytes: Vec<u8>) -> Result<(), MeshError> {
        self.0
            .send(Message::Binary(Bytes::from(bytes)))
            .await
            .map_err(|err| MeshError::ConnectionLost {
                peer: "mesh".to_owned(),
                reason: err.to_string(),
            })
    }

    /// 关闭底层 WebSocket 写半部。
    pub(crate) async fn close(&mut self) {
        let _ = self.0.close().await;
    }
}
