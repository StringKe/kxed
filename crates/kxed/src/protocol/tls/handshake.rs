use super::{record_handshake, record_handshake_failure};
use crate::server::TlsKeyExchangePolicy;
use rustls::RootCertStore;
use rustls::crypto::CryptoProvider;
use rustls::pki_types::CertificateDer;
use rustls::pki_types::pem::PemObject;
use rustls::server::WebPkiClientVerifier;
use rustls::server::danger::ClientCertVerifier;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncRead, AsyncWrite};
use tokio_rustls::TlsAcceptor;
use tokio_rustls::server::TlsStream;

/// 同一个 listener 的握手入口；握手在连接 task 里做，accept 循环不被慢握手阻塞。
#[derive(Clone)]
pub(crate) struct TlsHandshake {
    pub(super) acceptor: TlsAcceptor,
    pub(super) timeout: Duration,
    pub(super) listener: &'static str,
}

impl TlsHandshake {
    pub(crate) fn timeout(&self) -> Duration {
        self.timeout
    }

    /// 握手成功计入 `kxed_tls_handshakes_total{protocol,version,key_exchange}`，失败或超时计入 `kxed_tls_handshake_failure_total{protocol}`，调用方随即关闭连接。
    pub(crate) async fn accept<IO>(&self, io: IO, timeout: Duration) -> Option<TlsStream<IO>>
    where
        IO: AsyncRead + AsyncWrite + Unpin,
    {
        match tokio::time::timeout(timeout, self.acceptor.accept(io)).await {
            Ok(Ok(stream)) => {
                let (_, connection) = stream.get_ref();
                let version = match connection.protocol_version() {
                    Some(rustls::ProtocolVersion::TLSv1_3) => "1.3",
                    Some(rustls::ProtocolVersion::TLSv1_2) => "1.2",
                    _ => "unknown",
                };
                let key_exchange = match connection.negotiated_key_exchange_group() {
                    Some(group) if is_hybrid_pq(group.name()) => "hybrid_pq",
                    _ => "classic",
                };
                record_handshake(self.listener, version, key_exchange);
                Some(stream)
            }
            Ok(Err(error)) => {
                tracing::debug!(category = "io", protocol = self.listener, lifecycle = "tls", error = %error, "TLS handshake failed");
                record_handshake_failure(self.listener);
                None
            }
            Err(_) => {
                tracing::debug!(
                    category = "io",
                    protocol = self.listener,
                    lifecycle = "tls",
                    "TLS handshake timed out"
                );
                record_handshake_failure(self.listener);
                None
            }
        }
    }
}

pub(crate) fn negotiated_h2<IO>(stream: &TlsStream<IO>) -> bool {
    stream.get_ref().1.alpn_protocol() == Some(b"h2")
}

pub(super) fn load_client_verifier(
    path: &Path,
    provider: Arc<CryptoProvider>,
) -> Result<Arc<dyn ClientCertVerifier>, String> {
    let bytes = std::fs::read(path).map_err(|error| {
        format!(
            "server.tls.client_ca_path {} cannot be read: {}",
            path.display(),
            error.kind()
        )
    })?;
    let certs = CertificateDer::pem_slice_iter(&bytes)
        .collect::<Result<Vec<_>, _>>()
        .map_err(|_| {
            format!(
                "server.tls.client_ca_path {} is not a PEM certificate bundle",
                path.display()
            )
        })?;
    if certs.is_empty() {
        return Err(format!(
            "server.tls.client_ca_path {} contains no CA certificate",
            path.display()
        ));
    }
    let mut roots = RootCertStore::empty();
    let (added, _) = roots.add_parsable_certificates(certs);
    if added == 0 {
        return Err(format!(
            "server.tls.client_ca_path {} contains no valid X.509 CA certificate",
            path.display()
        ));
    }
    WebPkiClientVerifier::builder_with_provider(Arc::new(roots), provider)
        .build()
        .map_err(|error| format!("server.tls.client_ca_path cannot build verifier: {error}"))
}

fn is_hybrid_pq(group: rustls::NamedGroup) -> bool {
    matches!(
        group,
        rustls::NamedGroup::X25519MLKEM768 | rustls::NamedGroup::secp256r1MLKEM768
    )
}

/// 同时编入两个 provider 时固定用 aws-lc-rs，不依赖进程级默认 provider。
/// 按 `key_exchange_policy` 显式排列或筛选密钥交换组。
#[cfg(feature = "tls")]
pub(super) fn provider(policy: TlsKeyExchangePolicy) -> Result<CryptoProvider, String> {
    use rustls::crypto::aws_lc_rs::{default_provider, kx_group};
    let mut provider = default_provider();
    provider.kx_groups = match policy {
        TlsKeyExchangePolicy::HybridPreferred => vec![
            kx_group::X25519MLKEM768,
            kx_group::X25519,
            kx_group::SECP256R1,
            kx_group::SECP384R1,
        ],
        TlsKeyExchangePolicy::HybridOnly => {
            vec![kx_group::X25519MLKEM768, kx_group::SECP256R1MLKEM768]
        }
        TlsKeyExchangePolicy::Classic => {
            vec![kx_group::X25519, kx_group::SECP256R1, kx_group::SECP384R1]
        }
    };
    Ok(provider)
}

#[cfg(all(feature = "tls-ring", not(feature = "tls")))]
#[allow(deprecated)] // rustls 0.23.48 起将 ring provider 标为 deprecated，保留作为显式 tls-ring 回退特性
pub(super) fn provider(policy: TlsKeyExchangePolicy) -> Result<CryptoProvider, String> {
    if policy == TlsKeyExchangePolicy::HybridOnly {
        return Err(
            "server.tls.key_exchange_policy \"hybrid_only\" requires kxed built with feature tls (aws-lc-rs)"
                .into(),
        );
    }
    Ok(rustls::crypto::ring::default_provider())
}
