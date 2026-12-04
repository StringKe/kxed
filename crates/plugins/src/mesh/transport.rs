use crate::mesh::error::MeshError;
use crate::mesh::protocol::MESH_SUBPROTOCOL;
use bytes::Bytes;
use futures_util::stream::{SplitSink, SplitStream};
use futures_util::{SinkExt, StreamExt};
use kxed_core::{ConnectionSink, Reject, Ws, WsFrame};
use rustls::pki_types::pem::PemObject;
use rustls::pki_types::{CertificateDer, ServerName};
use rustls::{ClientConfig, RootCertStore};
use std::io;
use std::net::IpAddr;
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll};
use std::time::{Duration, Instant};
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio::net::TcpStream;
use tokio_rustls::client::TlsStream;
use tokio_rustls::TlsConnector;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::http::HeaderValue;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::WebSocketStream;
use url::Url;

/// 出站 WebSocket 底层传输流，统一包装明文 TCP 与 rustls TLS 流。
pub(crate) enum MeshStreamIo {
    Plain(TcpStream),
    Tls(Box<TlsStream<TcpStream>>),
}

impl AsyncRead for MeshStreamIo {
    fn poll_read(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        match self.get_mut() {
            Self::Plain(stream) => Pin::new(stream).poll_read(cx, buf),
            Self::Tls(stream) => Pin::new(stream.as_mut()).poll_read(cx, buf),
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
            Self::Tls(stream) => Pin::new(stream.as_mut()).poll_write(cx, buf),
        }
    }

    fn poll_flush(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        match self.get_mut() {
            Self::Plain(stream) => Pin::new(stream).poll_flush(cx),
            Self::Tls(stream) => Pin::new(stream.as_mut()).poll_flush(cx),
        }
    }

    fn poll_shutdown(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        match self.get_mut() {
            Self::Plain(stream) => Pin::new(stream).poll_shutdown(cx),
            Self::Tls(stream) => Pin::new(stream.as_mut()).poll_shutdown(cx),
        }
    }
}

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
    parse_ca_certs(ca_pem).map(|_| ())
}

/// 构造基于 `rustls + ring + webpki-roots` 的 TLS 客户端配置（不抢占全局 CryptoProvider）。
pub(crate) fn build_tls_client_config(
    ca_pem: Option<&str>,
) -> Result<Arc<ClientConfig>, MeshError> {
    let mut roots = RootCertStore::empty();
    roots.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
    if let Some(pem) = ca_pem {
        let certs = parse_ca_certs(pem).map_err(|message| MeshError::Config { message })?;
        for cert in certs {
            roots.add(cert).map_err(|err| MeshError::Config {
                message: format!("invalid tls_ca_pem certificate: {err}"),
            })?;
        }
    }
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let config = ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .map_err(|err| MeshError::Config {
            message: format!("mesh tls provider setup failed: {err}"),
        })?
        .with_root_certificates(roots)
        .with_no_client_auth();
    Ok(Arc::new(config))
}

fn parse_ca_certs(ca_pem: &str) -> Result<Vec<CertificateDer<'static>>, String> {
    if ca_pem.trim().is_empty() {
        return Err("tls_ca_pem must not be empty".to_owned());
    }
    let mut certs = Vec::new();
    for item in CertificateDer::pem_slice_iter(ca_pem.as_bytes()) {
        let cert = item.map_err(|err| format!("invalid tls_ca_pem PEM: {err}"))?;
        certs.push(cert);
    }
    if certs.is_empty() {
        return Err("tls_ca_pem contains no X.509 certificates".to_owned());
    }
    Ok(certs)
}

fn parse_server_name(host: &str) -> Result<ServerName<'static>, MeshError> {
    let stripped = host
        .strip_prefix('[')
        .and_then(|inner| inner.strip_suffix(']'))
        .unwrap_or(host);
    if let Ok(ip) = stripped.parse::<IpAddr>() {
        return Ok(ServerName::from(ip));
    }
    ServerName::try_from(stripped.to_owned()).map_err(|_| MeshError::Config {
        message: format!("invalid mesh TLS server name `{host}`"),
    })
}

fn format_host_port(host: &str, port: u16) -> String {
    if host.contains(':') && !host.starts_with('[') {
        format!("[{host}]:{port}")
    } else {
        format!("{host}:{port}")
    }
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
    let addr = format_host_port(host, port);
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
