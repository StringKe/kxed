use super::handshake::{load_client_verifier, provider, TlsHandshake};
use super::redirect::AcmeChallengeStore;
use super::sni::SniReloadingResolver;
use super::{record_not_after, record_reload, TlsAcceptors};
use crate::plugin::{PluginResult, PluginStopToken};
use crate::runtime::TlsSettings;
use rustls::crypto::CryptoProvider;
use rustls::pki_types::pem::PemObject;
use rustls::pki_types::{CertificateDer, PrivateKeyDer};
use rustls::sign::CertifiedKey;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;
use tokio_rustls::TlsAcceptor;

#[derive(Clone)]
struct WatchedCert {
    domains: Vec<String>,
    cert_path: PathBuf,
    key_path: PathBuf,
    cert_key_name: String,
    key_key_name: String,
}

#[derive(PartialEq, Eq)]
struct DiskSnapshot {
    default: Option<(Vec<u8>, Vec<u8>)>,
    entries: Vec<(Vec<u8>, Vec<u8>)>,
}

pub(super) struct Reloader {
    reload_interval: Duration,
    default_pair: Option<(PathBuf, PathBuf)>,
    watched: Vec<WatchedCert>,
    provider: Arc<CryptoProvider>,
    resolver: Arc<SniReloadingResolver>,
    last: DiskSnapshot,
}

impl Reloader {
    /// k8s Secret 卷是 `..data` 符号链接的原子替换，按内容轮询比文件事件更可靠。
    /// 任意新文件解析失败或密钥不匹配时继续使用在役证书，只计数并告警。
    pub(super) async fn run(mut self, stop: PluginStopToken) -> PluginResult {
        loop {
            tokio::select! {
                biased;
                () = stop.cancelled() => return Ok(()),
                () = tokio::time::sleep(self.reload_interval) => {}
            }
            self.poll().await;
        }
    }

    async fn poll(&mut self) {
        let default_pair = self.default_pair.clone();
        let watched = self.watched.clone();
        let read =
            tokio::task::spawn_blocking(move || read_disk_snapshot(default_pair, &watched)).await;
        let snapshot = match read {
            Ok(Ok(snapshot)) => snapshot,
            Ok(Err(error)) => return reload_failed(&error),
            Err(error) => {
                return reload_failed(&format!("certificate reader task failed: {error}"))
            }
        };
        if snapshot == self.last {
            record_reload("unchanged");
            return;
        }
        match parse_disk_snapshot(&self.default_pair, &self.watched, &snapshot, &self.provider) {
            Ok((default_key, entries, min_not_after)) => {
                self.resolver.update_disk(default_key, entries);
                if let Some(not_after) = min_not_after {
                    record_not_after(not_after);
                }
                self.last = snapshot;
                record_reload("ok");
                tracing::info!(target: "kxed::runtime", category = "tls", "TLS certificates reloaded");
            }
            Err(error) => reload_failed(&error),
        }
    }
}

fn read_disk_snapshot(
    default_pair: Option<(PathBuf, PathBuf)>,
    watched: &[WatchedCert],
) -> Result<DiskSnapshot, String> {
    let default = match default_pair {
        Some((cert_path, key_path)) => Some((
            read_file_err(&cert_path, "cert_path")?,
            read_file_err(&key_path, "key_path")?,
        )),
        None => None,
    };
    let mut entries = Vec::with_capacity(watched.len());
    for entry in watched {
        entries.push((
            read_file_err(&entry.cert_path, &entry.cert_key_name)?,
            read_file_err(&entry.key_path, &entry.key_key_name)?,
        ));
    }
    Ok(DiskSnapshot { default, entries })
}

fn read_file_err(path: &Path, key: &str) -> Result<Vec<u8>, String> {
    std::fs::read(path).map_err(|error| {
        format!(
            "server.tls.{key} {} cannot be read: {}",
            path.display(),
            error.kind()
        )
    })
}

type ParsedDiskCerts = (
    Option<Arc<CertifiedKey>>,
    Vec<(Vec<String>, Arc<CertifiedKey>)>,
    Option<i64>,
);

fn parse_disk_snapshot(
    default_pair: &Option<(PathBuf, PathBuf)>,
    watched: &[WatchedCert],
    snapshot: &DiskSnapshot,
    provider: &CryptoProvider,
) -> Result<ParsedDiskCerts, String> {
    let mut min_not_after: Option<i64> = None;
    let default_key = match (default_pair, &snapshot.default) {
        (Some((cert_path, key_path)), Some((cert, key))) => {
            let (certified, not_after) = parse_certified_key(
                cert,
                key,
                &format!("server.tls.cert_path {}", cert_path.display()),
                &format!("server.tls.key_path {}", key_path.display()),
                provider,
            )?;
            update_min_expiry(&mut min_not_after, not_after);
            Some(Arc::new(certified))
        }
        _ => None,
    };
    let mut parsed_entries = Vec::with_capacity(watched.len());
    for (entry, (cert, key)) in watched.iter().zip(&snapshot.entries) {
        let (certified, not_after) = parse_certified_key(
            cert,
            key,
            &format!(
                "server.tls.{} {}",
                entry.cert_key_name,
                entry.cert_path.display()
            ),
            &format!(
                "server.tls.{} {}",
                entry.key_key_name,
                entry.key_path.display()
            ),
            provider,
        )?;
        update_min_expiry(&mut min_not_after, not_after);
        parsed_entries.push((entry.domains.clone(), Arc::new(certified)));
    }
    Ok((default_key, parsed_entries, min_not_after))
}

fn update_min_expiry(target: &mut Option<i64>, candidate: i64) {
    *target = Some(match *target {
        Some(existing) => existing.min(candidate),
        None => candidate,
    });
}

fn reload_failed(error: &str) {
    record_reload("error");
    tracing::warn!(target: "kxed::runtime", category = "tls", error, "TLS certificate reload failed; the previous certificate stays in use");
}

pub(super) fn acceptors(settings: &TlsSettings, http2: bool) -> Result<TlsAcceptors, String> {
    let provider = Arc::new(provider(settings.key_exchange_policy)?);
    let default_pair = settings.default_cert_pair();
    let watched: Vec<WatchedCert> = settings
        .certs
        .iter()
        .enumerate()
        .map(|(index, entry)| WatchedCert {
            domains: entry.domains.clone(),
            cert_path: entry.cert_path.clone(),
            key_path: entry.key_path.clone(),
            cert_key_name: format!("certs[{index}].cert_path"),
            key_key_name: format!("certs[{index}].key_path"),
        })
        .collect();
    let snapshot = read_disk_snapshot(default_pair.clone(), &watched)?;
    #[cfg_attr(not(feature = "tls-acme"), allow(unused_mut))]
    let (default_key, entries, mut min_not_after) =
        parse_disk_snapshot(&default_pair, &watched, &snapshot, &provider)?;
    let resolver = Arc::new(SniReloadingResolver::new(default_key, entries));
    let challenges = AcmeChallengeStore::default();

    #[cfg(feature = "tls-acme")]
    let acme_runner = settings.acme.as_ref().map(|acme| {
        let dns = acme.dns.as_ref().map(|dns| super::acme_dns::Dns01Config {
            provider: if dns.provider.is_cloudflare() {
                super::acme_dns::DnsProvider::Cloudflare
            } else {
                super::acme_dns::DnsProvider::Webhook
            },
            api_token: dns.api_token.clone(),
            zone_id: dns.zone_id.clone(),
            api_base_url: dns.api_base_url.clone(),
            webhook_url: dns.webhook_url.clone(),
            propagation_wait: dns.propagation_wait,
        });
        let config = super::acme::AcmeConfig {
            domains: acme.domains.clone(),
            email: acme.email.clone(),
            directory: acme.directory.clone(),
            cache_dir: acme.cache_dir.clone(),
            renew_before: acme.renew_before,
            challenge: if acme.challenge.is_dns01() {
                super::acme::AcmeChallengeMode::Dns01
            } else {
                super::acme::AcmeChallengeMode::Http01
            },
            dns,
        };
        let cached = super::acme_cache::load_cached_cert(
            &config.cache_dir,
            &config.domains,
            config.renew_before,
            &provider,
        );
        if let Some(ref cert) = cached {
            resolver.update_acme(config.domains.clone(), Arc::new(cert.key.clone()));
            update_min_expiry(&mut min_not_after, cert.not_after);
        }
        super::acme::AcmeRunner::new(
            config,
            provider.clone(),
            resolver.clone(),
            challenges.clone(),
            cached.as_ref(),
        )
    });

    if let Some(not_after) = min_not_after {
        record_not_after(not_after);
    }

    let client_verifier = settings
        .client_ca_path
        .as_deref()
        .map(|path| load_client_verifier(path, provider.clone()))
        .transpose()?;

    let handshake = |alpn: &[&[u8]], listener: &'static str| -> Result<TlsHandshake, String> {
        let versions: &[&rustls::SupportedProtocolVersion] = if settings.tls13_only() {
            &[&rustls::version::TLS13]
        } else {
            &[&rustls::version::TLS13, &rustls::version::TLS12]
        };
        let builder = rustls::ServerConfig::builder_with_provider(provider.clone())
            .with_protocol_versions(versions)
            .map_err(|error| format!("server.tls cannot be configured: {error}"))?;
        let mut config = match &client_verifier {
            Some(verifier) => builder
                .with_client_cert_verifier(verifier.clone())
                .with_cert_resolver(resolver.clone()),
            None => builder
                .with_no_client_auth()
                .with_cert_resolver(resolver.clone()),
        };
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
    let has_disk_certs = default_pair.is_some() || !watched.is_empty();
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
        reloader: has_disk_certs.then_some(Reloader {
            reload_interval: settings.reload_interval,
            default_pair,
            watched,
            provider,
            resolver,
            last: snapshot,
        }),
        challenges,
        #[cfg(feature = "tls-acme")]
        acme: acme_runner,
    })
}

/// 错误只给出键名与路径：PEM 内容与解析细节可能含私钥材料。
pub(super) fn parse_certified_key(
    cert: &[u8],
    key: &[u8],
    cert_label: &str,
    key_label: &str,
    provider: &CryptoProvider,
) -> Result<(CertifiedKey, i64), String> {
    let chain = CertificateDer::pem_slice_iter(cert)
        .collect::<Result<Vec<_>, _>>()
        .map_err(|_| format!("{cert_label} is not a PEM certificate chain"))?;
    let Some(leaf) = chain.first() else {
        return Err(format!("{cert_label} contains no certificate"));
    };
    let not_after = x509_parser::parse_x509_certificate(leaf)
        .map(|(_, parsed)| parsed.validity().not_after.timestamp())
        .map_err(|_| format!("{cert_label} is not a valid X.509 certificate"))?;
    let private = PrivateKeyDer::from_pem_slice(key)
        .map_err(|_| format!("{key_label} is not a PEM private key"))?;
    let certified = CertifiedKey::from_der(chain, private, provider)
        .map_err(|_| format!("{key_label} does not match the certificate in {cert_label}"))?;
    Ok((certified, not_after))
}
