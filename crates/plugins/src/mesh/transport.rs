use crate::mesh::error::MeshError;
use crate::mesh::protocol::MESH_SUBPROTOCOL;
use bytes::Bytes;
use futures_util::stream::{SplitSink, SplitStream};
use futures_util::{SinkExt, StreamExt};
use kxed_core::{ConnectionSink, Reject, Ws, WsFrame};
use std::sync::Arc;
use std::time::Duration;
use tokio::net::TcpStream;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::http::HeaderValue;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream};

type OutboundWs = WebSocketStream<MaybeTlsStream<TcpStream>>;

/// 统一接听端 `kxed_core::Ws` 与拨号端 `tokio_tungstenite` 的读半部。
pub(crate) enum TransportReader {
    Inbound(Ws),
    Outbound(SplitStream<OutboundWs>),
}

/// 统一接听端 `ConnectionSink` 与拨号端 `SplitSink` 的写半部。
pub(crate) enum TransportWriter {
    Inbound(Arc<dyn ConnectionSink>),
    Outbound(SplitSink<OutboundWs, Message>),
}

/// 将入站 `kxed_core::Ws` 拆分为统一读写半部。
pub(crate) fn split_inbound(ws: Ws) -> (TransportReader, TransportWriter) {
    let sink = Arc::clone(ws.sink());
    (TransportReader::Inbound(ws), TransportWriter::Inbound(sink))
}

/// 拨号连接远端 Mesh WebSocket 端点并协商 `kxed-mesh-v1` 子协议。
pub(crate) async fn dial_outbound(
    url: &str,
) -> Result<(TransportReader, TransportWriter), MeshError> {
    let mut request = url.into_client_request().map_err(|err| MeshError::Config {
        message: format!("invalid mesh peer url `{url}`: {err}"),
    })?;
    request.headers_mut().insert(
        "Sec-WebSocket-Protocol",
        HeaderValue::from_static(MESH_SUBPROTOCOL),
    );
    let (stream, _response) = tokio_tungstenite::connect_async(request)
        .await
        .map_err(|err| MeshError::ConnectionLost {
            peer: url.to_owned(),
            reason: err.to_string(),
        })?;
    let (sink, reader) = stream.split();
    Ok((
        TransportReader::Outbound(reader),
        TransportWriter::Outbound(sink),
    ))
}

impl TransportReader {
    /// 读取下一条二进制帧；对端正常关闭返回 `Ok(None)`。
    pub(crate) async fn recv_binary(&mut self) -> Result<Option<Vec<u8>>, MeshError> {
        match self {
            Self::Inbound(ws) => match ws.recv().await {
                Ok(Some(WsFrame::Binary(bytes))) => Ok(Some(bytes.to_vec())),
                Ok(Some(WsFrame::Text(_))) => Err(MeshError::Protocol {
                    message: "mesh expects binary WebSocket frames".to_owned(),
                }),
                Ok(None) => Ok(None),
                Err(err) => Err(MeshError::ConnectionLost {
                    peer: "inbound".to_owned(),
                    reason: err.to_string(),
                }),
            },
            Self::Outbound(stream) => loop {
                match stream.next().await {
                    Some(Ok(Message::Binary(bytes))) => return Ok(Some(bytes.to_vec())),
                    Some(Ok(Message::Ping(_) | Message::Pong(_) | Message::Frame(_))) => continue,
                    Some(Ok(Message::Close(_))) | None => return Ok(None),
                    Some(Ok(Message::Text(_))) => {
                        return Err(MeshError::Protocol {
                            message: "mesh expects binary WebSocket frames".to_owned(),
                        });
                    }
                    Some(Err(err)) => {
                        return Err(MeshError::ConnectionLost {
                            peer: "outbound".to_owned(),
                            reason: err.to_string(),
                        });
                    }
                }
            },
        }
    }
}

impl TransportWriter {
    /// 写入一条二进制帧。
    pub(crate) async fn send_binary(&mut self, bytes: Vec<u8>) -> Result<(), MeshError> {
        match self {
            Self::Inbound(sink) => {
                let payload = Bytes::from(bytes);
                for _ in 0..16 {
                    match sink.send_bytes(payload.clone()) {
                        Ok(()) => return Ok(()),
                        Err(Reject::Busy) => tokio::time::sleep(Duration::from_millis(5)).await,
                        Err(err) => {
                            return Err(MeshError::ConnectionLost {
                                peer: "inbound".to_owned(),
                                reason: format!("inbound sink rejected frame: {err:?}"),
                            });
                        }
                    }
                }
                Err(MeshError::Overloaded {
                    peer: "inbound".to_owned(),
                })
            }
            Self::Outbound(sink) => sink
                .send(Message::Binary(Bytes::from(bytes)))
                .await
                .map_err(|err| MeshError::ConnectionLost {
                    peer: "outbound".to_owned(),
                    reason: err.to_string(),
                }),
        }
    }

    /// 关闭底层 WebSocket 写半部。
    pub(crate) async fn close(&mut self) {
        match self {
            Self::Inbound(sink) => {
                let _ = sink.close();
            }
            Self::Outbound(sink) => {
                let _ = sink.close().await;
            }
        }
    }
}
