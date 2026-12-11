use crate::mesh::error::MeshError;
use crate::mesh::protocol::MESH_SUBPROTOCOL;
use bytes::Bytes;
use futures_util::stream::{SplitSink, SplitStream};
use futures_util::{SinkExt, StreamExt};
use kxed_core::{ConnectionSink, Reject, Ws, WsFrame};
use kxed_runtime::tls_client::TlsStreamIo;
use rustls::pki_types::ServerName;
use rustls::ClientConfig;
use std::net::IpAddr;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::net::TcpStream;
use tokio_rustls::TlsConnector;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::http::HeaderValue;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::WebSocketStream;
use url::Url;

/// 出站 WebSocket 底层传输流，复用 `kxed_runtime::tls_client::TlsStreamIo`。
pub(crate) type MeshStreamIo = TlsStreamIo;

type OutboundWs = WebSocketStream<MeshStreamIo>;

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

/// 校验自定义根证书 PEM 文本至少包含一张合法 X.509 证书。
pub(crate) fn validate_tls_ca_pem(ca_pem: &str) -> Result<(), String> {
    kxed_runtime::tls_client::parse_ca_certs(ca_pem).map(|_| ())
}

/// 构造统一 TLS 客户端配置（合并系统根证书、`webpki-roots` 与可选自定义 CA PEM）。
pub(crate) fn build_tls_client_config(
    ca_pem: Option<&str>,
) -> Result<Arc<ClientConfig>, MeshError> {
    kxed_runtime::tls_client::build_client_config(ca_pem)
        .map(Arc::new)
        .map_err(|message| MeshError::Config { message })
}

fn parse_server_name(host: &str) -> Result<ServerName<'static>, MeshError> {
    let stripped = kxed_utils::net::strip_ipv6_brackets(host);
    if let Ok(ip) = stripped.parse::<IpAddr>() {
        return Ok(ServerName::from(ip));
    }
    ServerName::try_from(stripped.to_owned()).map_err(|_| MeshError::Config {
        message: format!("invalid mesh TLS server name `{host}`"),
    })
}

/// 拨号连接远端 Mesh WebSocket 端点（支持 `ws://` 与真实 `wss://` TLS）并协商 `kxed-mesh-v1` 子协议。
pub(crate) async fn dial_outbound(
    url: &str,
    dial_timeout: Duration,
    tls_config: Option<Arc<ClientConfig>>,
) -> Result<(TransportReader, TransportWriter), MeshError> {
    let parsed = Url::parse(url).map_err(|err| MeshError::Config {
        message: format!("invalid mesh peer url `{url}`: {err}"),
    })?;
    let use_tls = match parsed.scheme() {
        "ws" => false,
        "wss" => true,
        other => {
            return Err(MeshError::Config {
                message: format!("unsupported mesh peer scheme `{other}` in `{url}`"),
            });
        }
    };
    let host = parsed.host_str().ok_or_else(|| MeshError::Config {
        message: format!("mesh peer url `{url}` missing host"),
    })?;
    let port = parsed
        .port_or_known_default()
        .ok_or_else(|| MeshError::Config {
            message: format!("mesh peer url `{url}` missing port"),
        })?;

    let mut request = url.into_client_request().map_err(|err| MeshError::Config {
        message: format!("invalid mesh peer url `{url}`: {err}"),
    })?;
    request.headers_mut().insert(
        "Sec-WebSocket-Protocol",
        HeaderValue::from_static(MESH_SUBPROTOCOL),
    );

    let started = Instant::now();
    let addr = kxed_utils::net::format_host_port(host, port);
    let tcp = tokio::time::timeout(dial_timeout, TcpStream::connect(&addr))
        .await
        .map_err(|_| MeshError::ConnectionLost {
            peer: url.to_owned(),
            reason: "tcp connect timed out".to_owned(),
        })?
        .map_err(|err| MeshError::ConnectionLost {
            peer: url.to_owned(),
            reason: err.to_string(),
        })?;
    let _ = tcp.set_nodelay(true);

    let io = if use_tls {
        let remaining = dial_timeout.saturating_sub(started.elapsed());
        if remaining.is_zero() {
            return Err(MeshError::ConnectionLost {
                peer: url.to_owned(),
                reason: "dial timed out before TLS handshake".to_owned(),
            });
        }
        let cfg = match tls_config {
            Some(existing) => existing,
            None => build_tls_client_config(None)?,
        };
        let server_name = parse_server_name(host)?;
        let connector = TlsConnector::from(cfg);
        let tls = tokio::time::timeout(remaining, connector.connect(server_name, tcp))
            .await
            .map_err(|_| MeshError::ConnectionLost {
                peer: url.to_owned(),
                reason: "TLS handshake timed out".to_owned(),
            })?
            .map_err(|err| MeshError::ConnectionLost {
                peer: url.to_owned(),
                reason: format!("TLS handshake failed: {err}"),
            })?;
        MeshStreamIo::Tls(Box::new(tls))
    } else {
        MeshStreamIo::Plain(tcp)
    };

    let remaining = dial_timeout.saturating_sub(started.elapsed());
    if remaining.is_zero() {
        return Err(MeshError::ConnectionLost {
            peer: url.to_owned(),
            reason: "dial timed out before WebSocket upgrade".to_owned(),
        });
    }
    let (stream, _response) =
        tokio::time::timeout(remaining, tokio_tungstenite::client_async(request, io))
            .await
            .map_err(|_| MeshError::ConnectionLost {
                peer: url.to_owned(),
                reason: "WebSocket upgrade timed out".to_owned(),
            })?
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
