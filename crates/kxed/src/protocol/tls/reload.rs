use super::{record_handshake_failure, record_not_after, record_reload, TlsAcceptors};
use crate::plugin::{PluginResult, PluginStopToken};
use crate::runtime::TlsSettings;
use arc_swap::ArcSwap;
use rustls::crypto::CryptoProvider;
use rustls::pki_types::pem::PemObject;
use rustls::pki_types::{CertificateDer, PrivateKeyDer};
use rustls::server::{ClientHello, ResolvesServerCert};
use rustls::sign::CertifiedKey;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncRead, AsyncWrite};
use tokio_rustls::server::TlsStream;
use tokio_rustls::TlsAcceptor;

/// 同一个 listener 的握手入口；握手在连接 task 里做，accept 循环不被慢握手阻塞。
#[derive(Clone)]
pub(crate) struct TlsHandshake {
    acceptor: TlsAcceptor,
    timeout: Duration,
    listener: &'static str,
}

impl TlsHandshake {
    pub(crate) fn timeout(&self) -> Duration {
        self.timeout
    }

    /// 握手失败或超时都计入 `kxed_tls_handshake_failures_total{listener}`，调用方随即关闭连接。
    pub(crate) async fn accept<IO>(&self, io: IO, timeout: Duration) -> Option<TlsStream<IO>>
    where
        IO: AsyncRead + AsyncWrite + Unpin,
    {
        match tokio::time::timeout(timeout, self.acceptor.accept(io)).await {
            Ok(Ok(stream)) => Some(stream),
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

#[derive(Debug)]
struct ReloadingResolver {
    current: ArcSwap<CertifiedKey>,
}

impl ResolvesServerCert for ReloadingResolver {
    fn resolve(&self, _hello: ClientHello<'_>) -> Option<Arc<CertifiedKey>> {
        Some(self.current.load_full())
    }
}

pub(super) struct Reloader {
    settings: TlsSettings,
    provider: Arc<CryptoProvider>,
    resolver: Arc<ReloadingResolver>,
    last: (Vec<u8>, Vec<u8>),
}

impl Reloader {
    /// k8s Secret 卷是 `..data` 符号链接的原子替换，按内容轮询比文件事件更可靠。
    /// 新文件解析失败或密钥不匹配时继续使用旧证书，只计数并告警。
    pub(super) async fn run(mut self, stop: PluginStopToken) -> PluginResult {
        loop {
            tokio::select! {
                biased;
                () = stop.cancelled() => return Ok(()),
                () = tokio::time::sleep(self.settings.reload_interval) => {}
            }
            self.poll().await;
        }
    }

    async fn poll(&mut self) {
        let read = tokio::try_join!(
            tokio::fs::read(&self.settings.cert_path),
            tokio::fs::read(&self.settings.key_path)
        );
        let files = match read {
            Ok(files) => files,
            Err(error) => {
                return reload_failed(&format!(
                    "certificate files cannot be read: {}",
                    error.kind()
                ))
            }
        };
        if files == self.last {
            record_reload("unchanged");
            return;
        }
        match certified_key(&self.settings, &files, &self.provider) {
            Ok(key) => {
                self.resolver.current.store(Arc::new(key));
                self.last = files;
                record_reload("ok");
                tracing::info!(target: "kxed::runtime", category = "tls", "TLS certificate reloaded");
            }
            Err(error) => reload_failed(&error),
        }
    }
}

fn reload_failed(error: &str) {
    record_reload("error");
    tracing::warn!(target: "kxed::runtime", category = "tls", error, "TLS certificate reload failed; the previous certificate stays in use");
}

pub(super) fn acceptors(settings: &TlsSettings, http2: bool) -> Result<TlsAcceptors, String> {
    let provider = Arc::new(provider());
    let read = |path: &PathBuf, key: &str| {
        std::fs::read(path).map_err(|error| {
            format!(
                "server.tls.{key} {} cannot be read: {}",
                path.display(),
                error.kind()
            )
        })
    };
    let files = (
        read(&settings.cert_path, "cert_path")?,
        read(&settings.key_path, "key_path")?,
    );
    let key = certified_key(settings, &files, &provider)?;
    let resolver = Arc::new(ReloadingResolver {
        current: ArcSwap::from_pointee(key),
    });
    let handshake = |alpn: &[&[u8]], listener: &'static str| -> Result<TlsHandshake, String> {
        let versions: &[&rustls::SupportedProtocolVersion] = if settings.tls13_only() {
            &[&rustls::version::TLS13]
        } else {
            &[&rustls::version::TLS13, &rustls::version::TLS12]
        };
        let mut config = rustls::ServerConfig::builder_with_provider(provider.clone())
            .with_protocol_versions(versions)
            .map_err(|error| format!("server.tls cannot be configured: {error}"))?
            .with_no_client_auth()
            .with_cert_resolver(resolver.clone());
        config.alpn_protocols = alpn.iter().map(|protocol| protocol.to_vec()).collect();
        Ok(TlsHandshake {
            acceptor: TlsAcceptor::from(Arc::new(config)),
            timeout: settings.handshake_timeout,
            listener,
        })
    };
    let http_alpn: &[&[u8]] = if http2 {
        &[b"h2", b"http/1.1"]
    } else {
        &[b"http/1.1"]
    };
    let listeners = settings.listeners;
    Ok(TlsAcceptors {
        http: listeners
            .http
            .then(|| handshake(http_alpn, "http"))
            .transpose()?,
        websocket: listeners
            .websocket
            .then(|| handshake(&[b"http/1.1"], "websocket"))
            .transpose()?,
        tcp: listeners.tcp.then(|| handshake(&[], "tcp")).transpose()?,
        reloader: Some(Reloader {
            settings: settings.clone(),
            provider,
            resolver,
            last: files,
        }),
    })
}

/// 错误只给出键名与路径：PEM 内容与解析细节可能含私钥材料。
fn certified_key(
    settings: &TlsSettings,
    (cert, key): &(Vec<u8>, Vec<u8>),
    provider: &CryptoProvider,
) -> Result<CertifiedKey, String> {
    let cert_path = settings.cert_path.display();
    let key_path = settings.key_path.display();
    let chain = CertificateDer::pem_slice_iter(cert)
        .collect::<Result<Vec<_>, _>>()
        .map_err(|_| format!("server.tls.cert_path {cert_path} is not a PEM certificate chain"))?;
    let Some(leaf) = chain.first() else {
        return Err(format!(
            "server.tls.cert_path {cert_path} contains no certificate"
        ));
    };
    let not_after = x509_parser::parse_x509_certificate(leaf)
        .map(|(_, parsed)| parsed.validity().not_after.timestamp())
        .map_err(|_| {
            format!("server.tls.cert_path {cert_path} is not a valid X.509 certificate")
        })?;
    let private = PrivateKeyDer::from_pem_slice(key)
        .map_err(|_| format!("server.tls.key_path {key_path} is not a PEM private key"))?;
    let certified = CertifiedKey::from_der(chain, private, provider)
        .map_err(|_| format!("server.tls.key_path {key_path} does not match the certificate in server.tls.cert_path {cert_path}"))?;
    record_not_after(not_after);
    Ok(certified)
}

/// 同时编入两个 provider 时固定用 aws-lc-rs，不依赖进程级默认 provider。
#[cfg(feature = "tls")]
fn provider() -> CryptoProvider {
    rustls::crypto::aws_lc_rs::default_provider()
}

#[cfg(all(feature = "tls-ring", not(feature = "tls")))]
fn provider() -> CryptoProvider {
    rustls::crypto::ring::default_provider()
}
