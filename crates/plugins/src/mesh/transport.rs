use crate::mesh::config::MeshTlsConfig;
use crate::mesh::error::MeshError;
use crate::mesh::protocol::MESH_SUBPROTOCOL;
use bytes::Bytes;
use futures_util::stream::{SplitSink, SplitStream};
use futures_util::{SinkExt, StreamExt};
use rustls::pki_types::pem::PemObject;
use rustls::pki_types::{CertificateDer, PrivateKeyDer, ServerName};
use rustls::{ClientConfig, ServerConfig};
use std::fmt;
use std::io;
use std::net::{IpAddr, SocketAddr};
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll};
use std::time::{Duration, Instant};
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio::net::TcpStream;
use tokio_rustls::TlsConnector;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::error::{CapacityError, Error as WsError};
use tokio_tungstenite::tungstenite::http::HeaderValue;
use tokio_tungstenite::tungstenite::protocol::WebSocketConfig;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::WebSocketStream;
use url::Url;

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

/// 读取并校验 `mesh.tls` 证书链与私钥 PEM，构造独立私网 Mesh 监听器的服务端 `rustls::ServerConfig`。
pub(crate) fn build_tls_server_config(tls: &MeshTlsConfig) -> Result<Arc<ServerConfig>, MeshError> {
    let cert_path = tls
        .cert_path
        .as_deref()
        .filter(|p| !p.as_os_str().is_empty())
        .ok_or_else(|| MeshError::Config {
            message: "mesh.tls.cert_path is required when mesh.tls.enabled is true".to_owned(),
        })?;
    let key_path = tls
        .key_path
        .as_deref()
        .filter(|p| !p.as_os_str().is_empty())
        .ok_or_else(|| MeshError::Config {
            message: "mesh.tls.key_path is required when mesh.tls.enabled is true".to_owned(),
        })?;

    let cert_bytes = std::fs::read(cert_path).map_err(|err| MeshError::Config {
        message: format!(
            "mesh.tls.cert_path {} cannot be read: {}",
            cert_path.display(),
            err.kind()
        ),
    })?;
    let key_bytes = std::fs::read(key_path).map_err(|err| MeshError::Config {
        message: format!(
            "mesh.tls.key_path {} cannot be read: {}",
            key_path.display(),
            err.kind()
        ),
    })?;

    let certs = CertificateDer::pem_slice_iter(&cert_bytes)
        .collect::<Result<Vec<_>, _>>()
        .map_err(|_| MeshError::Config {
            message: format!(
                "mesh.tls.cert_path {} is not a valid PEM certificate chain",
                cert_path.display()
            ),
        })?;
    if certs.is_empty() {
        return Err(MeshError::Config {
            message: format!(
                "mesh.tls.cert_path {} contains no X.509 certificates",
                cert_path.display()
            ),
        });
    }

    let private_key = PrivateKeyDer::from_pem_slice(&key_bytes).map_err(|_| MeshError::Config {
        message: format!(
            "mesh.tls.key_path {} is not a valid PEM private key",
            key_path.display()
        ),
    })?;

    let provider = kxed_runtime::tls_client::default_crypto_provider();
    let mut config = ServerConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .map_err(|err| MeshError::Config {
            message: format!("mesh.tls server setup failed: {err}"),
        })?
        .with_no_client_auth()
        .with_single_cert(certs, private_key)
        .map_err(|_| MeshError::Config {
            message: format!(
                "mesh.tls.key_path {} does not match mesh.tls.cert_path {}",
                key_path.display(),
                cert_path.display()
            ),
        })?;
    config.alpn_protocols = vec![b"http/1.1".to_vec()];
    Ok(Arc::new(config))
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

fn parse_dial_url(url: &str) -> Result<(bool, String, u16), MeshError> {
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
    let host = parsed
        .host_str()
        .ok_or_else(|| MeshError::Config {
            message: format!("mesh peer url `{url}` missing host"),
        })?
        .to_owned();
    let port = parsed
        .port_or_known_default()
        .ok_or_else(|| MeshError::Config {
            message: format!("mesh peer url `{url}` missing port"),
        })?;
    Ok((use_tls, host, port))
}

/// 拨号连接远端 Mesh WebSocket 端点（支持 `ws://` 与真实 `wss://` TLS）并协商 `kxed-mesh-v1` 子协议。
#[cfg(test)]
pub(crate) async fn dial_outbound(
    url: &str,
    dial_timeout: Duration,
    max_frame_bytes: usize,
    tls_config: Option<Arc<ClientConfig>>,
) -> Result<(TransportReader, TransportWriter), MeshError> {
    let (use_tls, host, port) = parse_dial_url(url)?;
    let started = Instant::now();
    let addr = kxed_utils::net::format_host_port(&host, port);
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
    complete_outbound_dial(
        url,
        use_tls,
        &host,
        tcp,
        started,
        dial_timeout,
        max_frame_bytes,
        tls_config,
    )
    .await
}

/// 直连指定已解析的 `SocketAddr` 并保留原 `url` 的 HTTP `Host` 请求头与 TLS SNI 校验。
pub(crate) async fn dial_outbound_addr(
    url: &str,
    resolved_addr: SocketAddr,
    dial_timeout: Duration,
    max_frame_bytes: usize,
    tls_config: Option<Arc<ClientConfig>>,
) -> Result<(TransportReader, TransportWriter), MeshError> {
    let (use_tls, host, _port) = parse_dial_url(url)?;
    let started = Instant::now();
    let tcp = tokio::time::timeout(dial_timeout, TcpStream::connect(resolved_addr))
        .await
        .map_err(|_| MeshError::ConnectionLost {
            peer: url.to_owned(),
            reason: "tcp connect timed out".to_owned(),
        })?
        .map_err(|err| MeshError::ConnectionLost {
            peer: url.to_owned(),
            reason: err.to_string(),
        })?;
    complete_outbound_dial(
        url,
        use_tls,
        &host,
        tcp,
        started,
        dial_timeout,
        max_frame_bytes,
        tls_config,
    )
    .await
}

#[allow(clippy::too_many_arguments)]
async fn complete_outbound_dial(
    url: &str,
    use_tls: bool,
    host: &str,
    tcp: TcpStream,
    started: Instant,
    dial_timeout: Duration,
    max_frame_bytes: usize,
    tls_config: Option<Arc<ClientConfig>>,
) -> Result<(TransportReader, TransportWriter), MeshError> {
    let _ = tcp.set_nodelay(true);

    let mut request = url.into_client_request().map_err(|err| MeshError::Config {
        message: format!("invalid mesh peer url `{url}`: {err}"),
    })?;
    request.headers_mut().insert(
        "Sec-WebSocket-Protocol",
        HeaderValue::from_static(MESH_SUBPROTOCOL),
    );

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
        MeshStreamIo::ClientTls(Box::new(tls))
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
    let (stream, _response) = tokio::time::timeout(
        remaining,
        tokio_tungstenite::client_async_with_config(request, io, Some(ws_config(max_frame_bytes))),
    )
    .await
    .map_err(|_| MeshError::ConnectionLost {
        peer: url.to_owned(),
        reason: "WebSocket upgrade timed out".to_owned(),
    })?
    .map_err(|err| MeshError::ConnectionLost {
        peer: url.to_owned(),
        reason: err.to_string(),
    })?;

    Ok(split_ws(stream))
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
