//! 进程内 TLS 与 HTTP/2 用例共用的证书、配置与客户端。

use kxed::config::ConfigLoader;
use rustls::pki_types::{CertificateDer, ServerName};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tokio::net::TcpStream;
use tokio_rustls::client::TlsStream;

pub(crate) struct Identity {
    pub(crate) cert_pem: String,
    pub(crate) key_pem: String,
    pub(crate) der: CertificateDer<'static>,
}

pub(crate) fn identity() -> Identity {
    let generated =
        rcgen::generate_simple_self_signed(vec!["localhost".to_owned()]).expect("certificate");
    Identity {
        cert_pem: generated.cert.pem(),
        key_pem: generated.signing_key.serialize_pem(),
        der: generated.cert.der().clone(),
    }
}

pub(crate) struct CertFiles {
    _dir: tempfile::TempDir,
    pub(crate) cert: PathBuf,
    pub(crate) key: PathBuf,
}

impl CertFiles {
    pub(crate) fn new(identity: &Identity) -> Self {
        let dir = tempfile::tempdir().expect("tempdir");
        let files = Self {
            cert: dir.path().join("tls.crt"),
            key: dir.path().join("tls.key"),
            _dir: dir,
        };
        files.write(&identity.cert_pem, &identity.key_pem);
        files
    }

    /// 先写临时文件再 rename，轮询不会读到一半的 PEM。
    pub(crate) fn write(&self, cert: &str, key: &str) {
        replace(&self.cert, cert);
        replace(&self.key, key);
    }
}

fn replace(path: &Path, contents: &str) {
    let staged = path.with_extension("staged");
    std::fs::write(&staged, contents).expect("write staged PEM");
    std::fs::rename(&staged, path).expect("replace PEM");
}

pub(crate) fn tls_config(files: &CertFiles, overrides: &[(&str, &str)]) -> ConfigLoader {
    let cert = files.cert.display().to_string();
    let key = files.key.display().to_string();
    let mut loader = ConfigLoader::testing();
    for (path, value) in [
        ("fabric.cluster.bind", "127.0.0.1:0"),
        ("fabric.gossip.bind", "127.0.0.1:0"),
        ("server.http.bind", "127.0.0.1:0"),
        ("server.tcp.bind", "127.0.0.1:0"),
        ("server.udp.bind", "127.0.0.1:0"),
        ("server.management.bind", "127.0.0.1:0"),
        ("tasks.storage.url", "sqlite::memory:"),
        ("server.tls.enabled", "true"),
        ("server.tls.cert_path", cert.as_str()),
        ("server.tls.key_path", key.as_str()),
    ]
    .iter()
    .chain(overrides)
    {
        loader = loader.with_override(path, *value).expect("override");
    }
    loader
}

#[cfg(feature = "tls")]
fn default_provider() -> rustls::crypto::CryptoProvider {
    rustls::crypto::aws_lc_rs::default_provider()
}

#[cfg(all(feature = "tls-ring", not(feature = "tls")))]
#[allow(deprecated)] // rustls 0.23.48 起将 ring provider 标为 deprecated，保留作为显式 tls-ring 回退特性
fn default_provider() -> rustls::crypto::CryptoProvider {
    rustls::crypto::ring::default_provider()
}

pub(crate) fn client_config(trusted: &[&Identity], alpn: &[&[u8]]) -> rustls::ClientConfig {
    client_config_with_kx(trusted, alpn, default_provider().kx_groups)
}

pub(crate) fn client_config_with_kx(
    trusted: &[&Identity],
    alpn: &[&[u8]],
    kx_groups: Vec<&'static dyn rustls::crypto::SupportedKxGroup>,
) -> rustls::ClientConfig {
    let mut roots = rustls::RootCertStore::empty();
    for identity in trusted {
        roots.add(identity.der.clone()).expect("trust anchor");
    }
    let mut provider = default_provider();
    provider.kx_groups = kx_groups;
    let mut config = rustls::ClientConfig::builder_with_provider(Arc::new(provider))
        .with_safe_default_protocol_versions()
        .expect("protocol versions")
        .with_root_certificates(roots)
        .with_no_client_auth();
    config.alpn_protocols = alpn.iter().map(|protocol| protocol.to_vec()).collect();
    config
}

pub(crate) async fn connect(
    addr: std::net::SocketAddr,
    config: rustls::ClientConfig,
) -> std::io::Result<TlsStream<TcpStream>> {
    let stream = TcpStream::connect(addr).await?;
    let connector = tokio_rustls::TlsConnector::from(Arc::new(config));
    connector
        .connect(
            ServerName::try_from("localhost").expect("server name"),
            stream,
        )
        .await
}

pub(crate) fn https_client(trusted: &[&Identity], alpn: &[&[u8]]) -> reqwest::Client {
    reqwest::Client::builder()
        .tls_backend_preconfigured(client_config(trusted, alpn))
        .resolve("localhost", "127.0.0.1:0".parse().unwrap())
        .build()
        .expect("HTTPS client")
}

pub(crate) async fn metric(management: std::net::SocketAddr, line_prefix: &str) -> u64 {
    let body = reqwest::get(format!("http://{management}/metrics"))
        .await
        .expect("scrape")
        .text()
        .await
        .expect("metrics body");
    body.lines()
        .find_map(|line| line.strip_prefix(line_prefix))
        .and_then(|value| value.trim().parse().ok())
        .unwrap_or_else(|| panic!("{line_prefix} is missing from /metrics"))
}
