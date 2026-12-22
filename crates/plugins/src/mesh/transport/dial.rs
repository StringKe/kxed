use super::tls::{build_tls_client_config, parse_server_name};
use super::{split_ws, ws_config, MeshStreamIo, TransportReader, TransportWriter};
use crate::mesh::error::MeshError;
use crate::mesh::protocol::MESH_SUBPROTOCOL;
use rustls::ClientConfig;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::net::TcpStream;
use tokio_rustls::TlsConnector;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::http::HeaderValue;
use url::Url;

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
