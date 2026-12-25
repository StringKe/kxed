//! 统一的出站 TLS 客户端配置与明文/TLS 传输流适配器。
//! 合并 `mail`、`mesh` 与 `redis` 重复的 `AsyncRead`/`AsyncWrite` 流包装与 `rustls::ClientConfig` 构建，
//! 并统一加载 `webpki-roots` 与 OS 系统根证书（支持企业私有 CA）以及可选自定义 CA PEM。

use rustls::crypto::CryptoProvider;
use rustls::pki_types::pem::PemObject;
use rustls::pki_types::{CertificateDer, ServerName};
use rustls::{ClientConfig, RootCertStore};
use std::fmt;
use std::io;
use std::net::IpAddr;
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll};
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio::net::TcpStream;
use tokio_rustls::client::TlsStream;

/// 统一的明文 TCP 与 rustls TLS 客户端流适配器。
pub enum TlsStreamIo {
    Plain(TcpStream),
    Tls(Box<TlsStream<TcpStream>>),
}

impl TlsStreamIo {
    /// 流是否已处于 TLS 加密保护之下。
    pub fn is_tls(&self) -> bool {
        matches!(self, Self::Tls(_))
    }
}

impl fmt::Debug for TlsStreamIo {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Plain(stream) => formatter
                .debug_tuple("TlsStreamIo::Plain")
                .field(&stream.peer_addr().ok())
                .finish(),
            Self::Tls(stream) => formatter
                .debug_tuple("TlsStreamIo::Tls")
                .field(&stream.get_ref().0.peer_addr().ok())
                .finish(),
        }
    }
}

impl AsyncRead for TlsStreamIo {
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

impl AsyncWrite for TlsStreamIo {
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

/// 解析自定义 CA PEM 文本，要求至少包含一张合法 X.509 证书。
pub fn parse_ca_certs(ca_pem: &str) -> Result<Vec<CertificateDer<'static>>, String> {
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

/// 将主机名或 IP（含 `[::1]` 形式）解析为 rustls `ServerName`。
pub fn parse_server_name(host: &str) -> Result<ServerName<'static>, String> {
    let stripped = kxed_utils::net::strip_ipv6_brackets(host);
    if let Ok(ip) = stripped.parse::<IpAddr>() {
        return Ok(ServerName::from(ip));
    }
    ServerName::try_from(stripped.to_owned())
        .map_err(|_| format!("invalid TLS server name: {host:?}"))
}

/// 加载统一的根证书库：合并编译期 `webpki-roots` 与 OS 系统根证书（支持企业私有 CA），并可选追加自定义 CA PEM。
pub fn load_root_cert_store(extra_ca_pem: Option<&str>) -> Result<RootCertStore, String> {
    let mut roots = RootCertStore::empty();
    roots.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());

    let native = rustls_native_certs::load_native_certs();
    let explicit_env =
        std::env::var_os("SSL_CERT_FILE").is_some() || std::env::var_os("SSL_CERT_DIR").is_some();
    if explicit_env && !native.errors.is_empty() {
        return Err(format!(
            "failed to load TLS root certificates from SSL_CERT_FILE/SSL_CERT_DIR: {}",
            native.errors[0]
        ));
    }
    if !native.errors.is_empty() {
        tracing::debug!(
            count = native.errors.len(),
            "some OS native root certificates could not be loaded; continuing with available roots"
        );
    }
    for cert in native.certs {
        let _ = roots.add(cert);
    }

    if let Some(pem) = extra_ca_pem {
        for cert in parse_ca_certs(pem)? {
            roots
                .add(cert)
                .map_err(|err| format!("invalid tls_ca_pem certificate: {err}"))?;
        }
    }
    Ok(roots)
}

/// 显式返回当前编译启用的 rustls `CryptoProvider`，不依赖或抢占进程全局 provider。
#[cfg(feature = "tls-client-aws-lc-rs")]
pub fn default_crypto_provider() -> Arc<CryptoProvider> {
    Arc::new(rustls::crypto::aws_lc_rs::default_provider())
}

/// 显式返回当前编译启用的 rustls `CryptoProvider`，不依赖或抢占进程全局 provider。
#[cfg(all(feature = "tls-client-ring", not(feature = "tls-client-aws-lc-rs")))]
#[allow(deprecated)] // rustls 0.23.49 起将 ring provider 标为 deprecated，保留作为显式 ring 回退特性
pub fn default_crypto_provider() -> Arc<CryptoProvider> {
    Arc::new(rustls::crypto::ring::default_provider())
}

/// 使用指定 `CryptoProvider` 构造统一 `rustls::ClientConfig`（合并系统根证书与 `webpki-roots`）。
pub fn build_client_config_with_provider(
    provider: Arc<CryptoProvider>,
    extra_ca_pem: Option<&str>,
) -> Result<ClientConfig, String> {
    let roots = load_root_cert_store(extra_ca_pem)?;
    ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .map_err(|err| format!("tls provider setup failed: {err}"))
        .map(|builder| builder.with_root_certificates(roots).with_no_client_auth())
}

/// 使用当前启用的默认 `CryptoProvider` 构造统一 `rustls::ClientConfig`。
#[cfg(any(feature = "tls-client-ring", feature = "tls-client-aws-lc-rs"))]
pub fn build_client_config(extra_ca_pem: Option<&str>) -> Result<ClientConfig, String> {
    build_client_config_with_provider(default_crypto_provider(), extra_ca_pem)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_server_name_accepts_dns_and_ips() {
        assert!(parse_server_name("imap.example.com").is_ok());
        assert!(parse_server_name("127.0.0.1").is_ok());
        assert!(parse_server_name("::1").is_ok());
        assert!(parse_server_name("[::1]").is_ok());
        assert!(parse_server_name("").is_err());
    }

    #[cfg(any(feature = "tls-client-ring", feature = "tls-client-aws-lc-rs"))]
    #[test]
    fn build_client_config_loads_roots_without_global_provider() {
        let config = build_client_config(None).expect("client config must build");
        assert!(config.alpn_protocols.is_empty());
    }
}
