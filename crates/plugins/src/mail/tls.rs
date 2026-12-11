use crate::mail::config::{check_host_and_port, check_tls_guard_for};
use crate::mail::{MailError, MailTlsMode};
use rustls::pki_types::ServerName;
use rustls::ClientConfig;
use std::sync::Arc;
use std::time::Duration;
use tokio::net::TcpStream;
use tokio_rustls::TlsConnector;

/// IMAP 与 POP3 共享的异步传输流，复用 `kxed_runtime::tls_client::TlsStreamIo`。
pub type MailStream = kxed_runtime::tls_client::TlsStreamIo;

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

/// 构造统一 TLS 客户端配置（合并系统根证书与 `webpki-roots`，不依赖全局 CryptoProvider）。
pub fn default_tls_client_config() -> Result<Arc<ClientConfig>, MailError> {
    kxed_runtime::tls_client::build_client_config(None)
        .map(Arc::new)
        .map_err(|reason| MailError::Unavailable {
            reason: format!("mail {reason}"),
        })
}

/// 将主机名或 IP（含 `[::1]` 形式）解析为 rustls `ServerName`。
pub fn parse_server_name(host: &str) -> Result<ServerName<'static>, MailError> {
    kxed_runtime::tls_client::parse_server_name(host).map_err(MailError::invalid_request)
}

/// 建立原始 TCP 连接（用于 `None` 或 `StartTls` 握手前），并开启 `TCP_NODELAY`。
pub async fn connect_tcp(host: &str, port: u16, timeout: Duration) -> Result<TcpStream, MailError> {
    check_host_and_port(host, port).map_err(MailError::invalid_request)?;
    let addr = kxed_utils::net::format_host_port(host, port);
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
