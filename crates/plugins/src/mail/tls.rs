use crate::mail::config::{check_host_and_port, check_tls_guard_for};
use crate::mail::{MailError, MailTlsMode};
use rustls::pki_types::ServerName;
use rustls::{ClientConfig, RootCertStore};
use std::fmt;
use std::io;
use std::net::IpAddr;
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll};
use std::time::Duration;
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio::net::TcpStream;
use tokio_rustls::client::TlsStream;
use tokio_rustls::TlsConnector;

/// IMAP 与 POP3 共享的异步传输流，统一包装明文 TCP 与 rustls TLS 流。
pub enum MailStream {
    Plain(TcpStream),
    Tls(Box<TlsStream<TcpStream>>),
}

impl MailStream {
    /// 流是否已处于 TLS 加密保护之下。
    pub fn is_tls(&self) -> bool {
        matches!(self, Self::Tls(_))
    }
}

impl fmt::Debug for MailStream {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Plain(stream) => formatter
                .debug_tuple("MailStream::Plain")
                .field(&stream.peer_addr().ok())
                .finish(),
            Self::Tls(stream) => formatter
                .debug_tuple("MailStream::Tls")
                .field(&stream.get_ref().0.peer_addr().ok())
                .finish(),
        }
    }
}

impl AsyncRead for MailStream {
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

impl AsyncWrite for MailStream {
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

/// 校验主机、端口与非回环明文降级护栏，供 IMAP 与 POP3 复用。
pub fn check_transport_guard(
    host: &str,
    port: u16,
    tls_mode: MailTlsMode,
    allow_insecure_plaintext: bool,
) -> Result<(), MailError> {
    check_host_and_port(host, port).map_err(MailError::invalid_request)?;
    check_tls_guard_for(host, tls_mode, allow_insecure_plaintext)
        .map_err(MailError::invalid_request)?;
    Ok(())
}

/// 构造基于 `rustls 0.23 + ring + webpki-roots` 的默认 TLS 客户端配置（不依赖全局 CryptoProvider）。
pub fn default_tls_client_config() -> Result<Arc<ClientConfig>, MailError> {
    let mut roots = RootCertStore::empty();
    roots.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let config = ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .map_err(|error| MailError::Unavailable {
            reason: format!("mail tls provider setup failed: {error}"),
        })?
        .with_root_certificates(roots)
        .with_no_client_auth();
    Ok(Arc::new(config))
}

/// 将主机名或 IP（含 `[::1]` 形式）解析为 rustls `ServerName`。
pub fn parse_server_name(host: &str) -> Result<ServerName<'static>, MailError> {
    let stripped = host
        .strip_prefix('[')
        .and_then(|inner| inner.strip_suffix(']'))
        .unwrap_or(host);
    if let Ok(ip) = stripped.parse::<IpAddr>() {
        return Ok(ServerName::from(ip));
    }
    ServerName::try_from(stripped.to_owned())
        .map_err(|_| MailError::invalid_request(format!("invalid TLS server name: {host:?}")))
}

/// 建立原始 TCP 连接（用于 `None` 或 `StartTls` 握手前），并开启 `TCP_NODELAY`。
pub async fn connect_tcp(host: &str, port: u16, timeout: Duration) -> Result<TcpStream, MailError> {
    check_host_and_port(host, port).map_err(MailError::invalid_request)?;
    let addr = format_host_port(host, port);
    let stream = tokio::time::timeout(timeout, TcpStream::connect(addr))
        .await
        .map_err(|_| MailError::Timeout {
            reason: format!("tcp connect to {host}:{port} timed out"),
        })?
        .map_err(|error| MailError::Unavailable {
            reason: format!("tcp connect to {host}:{port} failed: {error}"),
        })?;
    let _ = stream.set_nodelay(true);
    Ok(stream)
}

/// 将已建立的明文 TCP 流升级为 rustls TLS 流（供 IMAP STARTTLS 与 POP3 STLS 复用）。
pub async fn upgrade_starttls(
    stream: TcpStream,
    host: &str,
    tls_config: Option<Arc<ClientConfig>>,
    timeout: Duration,
) -> Result<MailStream, MailError> {
    let server_name = parse_server_name(host)?;
    let config = match tls_config {
        Some(custom) => custom,
        None => default_tls_client_config()?,
    };
    let connector = TlsConnector::from(config);
    let tls_stream = tokio::time::timeout(timeout, connector.connect(server_name, stream))
        .await
        .map_err(|_| MailError::Timeout {
            reason: format!("tls handshake with {host} timed out"),
        })?
        .map_err(|error| MailError::Unavailable {
            reason: format!("tls handshake with {host} failed: {error}"),
        })?;
    Ok(MailStream::Tls(Box::new(tls_stream)))
}

/// 建立隐式 TLS 连接（IMAPS 993 / POP3S 995）。
pub async fn connect_implicit_tls(
    host: &str,
    port: u16,
    tls_config: Option<Arc<ClientConfig>>,
    timeout: Duration,
) -> Result<MailStream, MailError> {
    let started = std::time::Instant::now();
    let tcp = connect_tcp(host, port, timeout).await?;
    let remaining = timeout.saturating_sub(started.elapsed());
    if remaining.is_zero() {
        return Err(MailError::Timeout {
            reason: format!("tls connect to {host}:{port} timed out before handshake"),
        });
    }
    upgrade_starttls(tcp, host, tls_config, remaining).await
}

/// 建立受护栏保护的明文连接；非回环主机须显式开启 `allow_insecure_plaintext`。
pub async fn connect_plain(
    host: &str,
    port: u16,
    allow_insecure_plaintext: bool,
    timeout: Duration,
) -> Result<MailStream, MailError> {
    check_transport_guard(host, port, MailTlsMode::None, allow_insecure_plaintext)?;
    let tcp = connect_tcp(host, port, timeout).await?;
    Ok(MailStream::Plain(tcp))
}

fn format_host_port(host: &str, port: u16) -> String {
    if host.contains(':') && !host.starts_with('[') {
        format!("[{host}]:{port}")
    } else {
        format!("{host}:{port}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_tls_client_config_uses_ring_without_global_provider() {
        let config = default_tls_client_config().expect("ring tls config must build");
        assert!(config.alpn_protocols.is_empty());
    }

    #[test]
    fn transport_guard_blocks_remote_plaintext_unless_explicit() {
        assert!(check_transport_guard("127.0.0.1", 143, MailTlsMode::None, false).is_ok());
        assert!(check_transport_guard("localhost", 110, MailTlsMode::None, false).is_ok());
        assert!(check_transport_guard("::1", 143, MailTlsMode::None, false).is_ok());
        assert!(
            check_transport_guard("imap.example.com", 993, MailTlsMode::Implicit, false).is_ok()
        );
        assert!(
            check_transport_guard("imap.example.com", 143, MailTlsMode::StartTls, false).is_ok()
        );

        let denied =
            check_transport_guard("imap.example.com", 143, MailTlsMode::None, false).unwrap_err();
        assert!(denied.to_string().contains("allow_insecure_plaintext"));
        assert!(check_transport_guard("imap.example.com", 143, MailTlsMode::None, true).is_ok());
    }

    #[test]
    fn parse_server_name_accepts_dns_and_ips() {
        assert!(parse_server_name("imap.example.com").is_ok());
        assert!(parse_server_name("127.0.0.1").is_ok());
        assert!(parse_server_name("::1").is_ok());
        assert!(parse_server_name("[::1]").is_ok());
        assert!(parse_server_name("").is_err());
    }
}
