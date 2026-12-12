use super::handshake::{load_client_verifier, provider, TlsHandshake};
use super::redirect::AcmeChallengeStore;
#[cfg(feature = "tls-acme")]
use super::reloader::update_min_expiry;
use super::reloader::{
    parse_disk_snapshot, read_disk_snapshot, Reloader, WatchedAcmeCache, WatchedCert,
};
use super::sni::SniReloadingResolver;
use super::{record_not_after, TlsAcceptors};
use crate::server::TlsSettings;
use rustls::crypto::CryptoProvider;
use rustls::pki_types::pem::PemObject;
use rustls::pki_types::{CertificateDer, PrivateKeyDer};
use rustls::sign::CertifiedKey;
use std::sync::Arc;
use tokio_rustls::TlsAcceptor;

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
    #[cfg(feature = "tls-acme")]
    let acme_cache = settings.acme.as_ref().map(|acme| WatchedAcmeCache {
        domains: acme.domains.clone(),
        cert_path: acme.cache_dir.join(super::acme_cache::CERT_FILE),
        key_path: acme.cache_dir.join(super::acme_cache::KEY_FILE),
    });
    #[cfg(not(feature = "tls-acme"))]
    let acme_cache: Option<WatchedAcmeCache> = None;

    let snapshot = read_disk_snapshot(default_pair.clone(), &watched, acme_cache.as_ref())?;
    #[cfg_attr(not(feature = "tls-acme"), allow(unused_mut))]
    let (default_key, entries, mut min_not_after) =
        parse_disk_snapshot(&default_pair, &watched, &snapshot, &provider)?;
    let resolver = Arc::new(SniReloadingResolver::new(default_key, entries));
    let challenges = AcmeChallengeStore::default();

    #[cfg(feature = "tls-acme")]
    let acme_runner = settings.acme.as_ref().map(|acme| {
        let dns = acme.dns.as_ref().map(|dns| {
            let provider = if dns.provider.is_cloudflare() {
                super::acme_dns::DnsProvider::Cloudflare
            } else if dns.provider.is_route53() {
                #[cfg(feature = "tls-acme-route53")]
                {
                    super::acme_dns::DnsProvider::Route53
                }
                #[cfg(not(feature = "tls-acme-route53"))]
                {
                    super::acme_dns::DnsProvider::Webhook
                }
            } else {
                super::acme_dns::DnsProvider::Webhook
            };
            super::acme_dns::Dns01Config {
                provider,
                api_token: dns.api_token.clone(),
                zone_id: dns.zone_id.clone(),
                api_base_url: dns.api_base_url.clone(),
                webhook_url: dns.webhook_url.clone(),
                #[cfg(feature = "tls-acme-route53")]
                aws_access_key_id: dns.aws_access_key_id.clone(),
                #[cfg(feature = "tls-acme-route53")]
                aws_secret_access_key: dns.aws_secret_access_key.clone(),
                #[cfg(feature = "tls-acme-route53")]
                aws_session_token: dns.aws_session_token.clone(),
                #[cfg(feature = "tls-acme-route53")]
                aws_region: dns.aws_region.clone(),
                #[cfg(feature = "tls-acme-route53")]
                change_poll_interval: None,
                propagation_wait: dns.propagation_wait,
            }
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
    let has_watched = default_pair.is_some() || !watched.is_empty() || acme_cache.is_some();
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
        reloader: has_watched.then_some(Reloader {
            reload_interval: settings.reload_interval,
            default_pair,
            watched,
            acme_cache,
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
