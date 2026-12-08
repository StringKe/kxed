use super::{
    bounded_duration, config_error, optional_config_addr, ConfigError, ConfigSection, ServerConfig,
};
use std::net::SocketAddr;
use std::path::PathBuf;
use std::time::Duration;

const MAX_ACME_RENEW_BEFORE: Duration = Duration::from_secs(365 * 24 * 60 * 60);

/// management 端口不在其中：kubelet 与本机探针始终走明文。
#[derive(serde::Deserialize)]
pub(super) struct TlsSection {
    enabled: bool,
    cert_path: Option<PathBuf>,
    key_path: Option<PathBuf>,
    certs: Vec<TlsCertEntrySection>,
    client_ca_path: Option<PathBuf>,
    http_redirect_bind: Option<String>,
    acme: AcmeSection,
    #[serde(with = "kxed_duration")]
    reload_interval: Duration,
    #[serde(with = "kxed_duration")]
    handshake_timeout: Duration,
    min_version: TlsVersion,
    key_exchange_policy: TlsKeyExchangePolicy,
    listeners: TlsListeners,
}

#[derive(serde::Deserialize)]
struct TlsCertEntrySection {
    domains: Vec<String>,
    cert_path: PathBuf,
    key_path: PathBuf,
}

#[derive(serde::Deserialize)]
struct AcmeSection {
    enabled: bool,
    domains: Vec<String>,
    email: Option<String>,
    directory: String,
    cache_dir: PathBuf,
    #[serde(with = "kxed_duration")]
    renew_before: Duration,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Deserialize)]
pub(crate) enum TlsVersion {
    #[serde(rename = "1.2")]
    Tls12,
    #[serde(rename = "1.3")]
    Tls13,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum TlsKeyExchangePolicy {
    #[default]
    HybridPreferred,
    HybridOnly,
    Classic,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Deserialize)]
pub(crate) struct TlsListeners {
    pub(crate) http: bool,
    pub(crate) websocket: bool,
    pub(crate) tcp: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(not(any(feature = "tls", feature = "tls-ring")), allow(dead_code))]
pub(crate) struct TlsCertEntry {
    pub(crate) domains: Vec<String>,
    pub(crate) cert_path: PathBuf,
    pub(crate) key_path: PathBuf,
}

#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(not(feature = "tls-acme"), allow(dead_code))]
pub(crate) struct AcmeSettings {
    pub(crate) domains: Vec<String>,
    pub(crate) email: Option<String>,
    pub(crate) directory: String,
    pub(crate) cache_dir: PathBuf,
    pub(crate) renew_before: Duration,
}

#[derive(Clone, Debug)]
#[cfg_attr(not(any(feature = "tls", feature = "tls-ring")), allow(dead_code))]
pub(crate) struct TlsSettings {
    pub(crate) cert_path: PathBuf,
    pub(crate) key_path: PathBuf,
    pub(crate) certs: Vec<TlsCertEntry>,
    pub(crate) client_ca_path: Option<PathBuf>,
    pub(crate) http_redirect_bind: Option<SocketAddr>,
    #[cfg_attr(not(feature = "tls-acme"), allow(dead_code))]
    pub(crate) acme: Option<AcmeSettings>,
    pub(crate) reload_interval: Duration,
    pub(crate) handshake_timeout: Duration,
    pub(crate) min_version: TlsVersion,
    pub(crate) key_exchange_policy: TlsKeyExchangePolicy,
    pub(crate) listeners: TlsListeners,
}

#[cfg_attr(not(any(feature = "tls", feature = "tls-ring")), allow(dead_code))]
impl TlsSettings {
    pub(crate) fn tls13_only(&self) -> bool {
        self.min_version == TlsVersion::Tls13
            || self.key_exchange_policy == TlsKeyExchangePolicy::HybridOnly
    }

    pub(crate) fn default_cert_pair(&self) -> Option<(PathBuf, PathBuf)> {
        if self.cert_path.as_os_str().is_empty() || self.key_path.as_os_str().is_empty() {
            None
        } else {
            Some((self.cert_path.clone(), self.key_path.clone()))
        }
    }
}

pub(super) fn defaults() -> serde_json::Value {
    serde_json::json!({
        "enabled": false,
        "cert_path": null,
        "key_path": null,
        "certs": [],
        "client_ca_path": null,
        "http_redirect_bind": null,
        "acme": {
            "enabled": false,
            "domains": [],
            "email": null,
            "directory": "letsencrypt",
            "cache_dir": "acme-cache",
            "renew_before": "30d"
        },
        "reload_interval": "30s",
        "handshake_timeout": "10s",
        "min_version": "1.2",
        "key_exchange_policy": "hybrid_preferred",
        "listeners": { "http": true, "websocket": true, "tcp": false }
    })
}

fn tls_err(msg: impl Into<String>) -> ConfigError {
    config_error(ServerConfig::NAMESPACE, msg)
}

impl TlsSection {
    pub(super) fn settings(&self) -> Result<Option<TlsSettings>, ConfigError> {
        if !self.enabled {
            return Ok(None);
        }
        if !cfg!(any(feature = "tls", feature = "tls-ring")) {
            return Err(tls_err(
                "tls.enabled requires kxed built with feature tls or tls-ring",
            ));
        }
        if self.key_exchange_policy == TlsKeyExchangePolicy::HybridOnly {
            if !cfg!(feature = "tls") {
                return Err(tls_err(
                    "tls.key_exchange_policy \"hybrid_only\" requires kxed built with feature tls (aws-lc-rs)",
                ));
            }
            if self.min_version != TlsVersion::Tls13 {
                return Err(tls_err(
                    "tls.key_exchange_policy \"hybrid_only\" requires server.tls.min_version = \"1.3\"",
                ));
            }
        }
        let http_redirect_bind = optional_config_addr(
            "server.tls.http_redirect_bind",
            self.http_redirect_bind.as_deref(),
        )?;
        let acme = self.acme.settings(http_redirect_bind)?;
        let (cert_path, key_path) = self.default_cert_pair(acme.is_some())?;
        let certs = parse_cert_entries(&self.certs)?;
        let client_ca_path = non_empty_path(&self.client_ca_path);
        Ok(Some(TlsSettings {
            cert_path,
            key_path,
            certs,
            client_ca_path,
            http_redirect_bind,
            acme,
            reload_interval: bounded_duration(
                "tls.reload_interval",
                self.reload_interval,
                Duration::from_secs(1),
                Duration::from_secs(60 * 60),
            )?,
            handshake_timeout: bounded_duration(
                "tls.handshake_timeout",
                self.handshake_timeout,
                Duration::from_millis(100),
                Duration::from_secs(60),
            )?,
            min_version: self.min_version,
            key_exchange_policy: self.key_exchange_policy,
            listeners: self.listeners,
        }))
    }

    fn default_cert_pair(&self, acme_enabled: bool) -> Result<(PathBuf, PathBuf), ConfigError> {
        let cert = non_empty_path(&self.cert_path);
        let key = non_empty_path(&self.key_path);
        match (cert, key) {
            (Some(cert), Some(key)) => Ok((cert, key)),
            (None, None) if acme_enabled => Ok((PathBuf::new(), PathBuf::new())),
            (None, _) => Err(tls_err("tls.cert_path is required when tls.enabled = true")),
            (Some(_), None) => Err(tls_err("tls.key_path is required when tls.enabled = true")),
        }
    }
}

impl AcmeSection {
    fn settings(&self, redirect: Option<SocketAddr>) -> Result<Option<AcmeSettings>, ConfigError> {
        if !self.enabled {
            return Ok(None);
        }
        if !cfg!(feature = "tls-acme") {
            return Err(tls_err(
                "tls.acme.enabled requires kxed built with feature tls-acme",
            ));
        }
        if self.domains.is_empty() {
            return Err(tls_err(
                "tls.acme.domains must not be empty when tls.acme.enabled = true",
            ));
        }
        let domains = validate_domains(&self.domains, "tls.acme.domains", false)?;
        if redirect.is_none() {
            return Err(tls_err(
                "tls.acme.enabled requires server.tls.http_redirect_bind for HTTP-01 challenges",
            ));
        }
        let email = match &self.email {
            Some(raw) if raw.trim().is_empty() => {
                return Err(tls_err("tls.acme.email cannot be empty"))
            }
            Some(raw) => Some(raw.trim().to_owned()),
            None => None,
        };
        let directory = self.directory.trim();
        let valid_dir = matches!(directory, "letsencrypt" | "letsencrypt-staging" | "zerossl")
            || directory.starts_with("https://")
            || directory.starts_with("http://");
        if !valid_dir {
            return Err(tls_err(
                "tls.acme.directory must be \"letsencrypt\", \"letsencrypt-staging\", \"zerossl\", or an http(s):// directory URL",
            ));
        }
        if self.cache_dir.as_os_str().is_empty() {
            return Err(tls_err("tls.acme.cache_dir cannot be empty"));
        }
        let renew_before = bounded_duration(
            "tls.acme.renew_before",
            self.renew_before,
            Duration::from_secs(1),
            MAX_ACME_RENEW_BEFORE,
        )?;
        Ok(Some(AcmeSettings {
            domains,
            email,
            directory: directory.to_owned(),
            cache_dir: self.cache_dir.clone(),
            renew_before,
        }))
    }
}

fn parse_cert_entries(entries: &[TlsCertEntrySection]) -> Result<Vec<TlsCertEntry>, ConfigError> {
    let mut parsed = Vec::with_capacity(entries.len());
    for (i, entry) in entries.iter().enumerate() {
        if entry.domains.is_empty() {
            return Err(tls_err(format!("tls.certs[{i}].domains must not be empty")));
        }
        let domains = validate_domains(&entry.domains, &format!("tls.certs[{i}].domains"), true)?;
        if entry.cert_path.as_os_str().is_empty() {
            return Err(tls_err(format!("tls.certs[{i}].cert_path cannot be empty")));
        }
        if entry.key_path.as_os_str().is_empty() {
            return Err(tls_err(format!("tls.certs[{i}].key_path cannot be empty")));
        }
        parsed.push(TlsCertEntry {
            domains,
            cert_path: entry.cert_path.clone(),
            key_path: entry.key_path.clone(),
        });
    }
    Ok(parsed)
}

fn validate_domains(
    raw: &[String],
    prefix: &str,
    allow_wildcard: bool,
) -> Result<Vec<String>, ConfigError> {
    raw.iter()
        .enumerate()
        .map(|(i, domain)| {
            validate_domain(domain, allow_wildcard)
                .map_err(|reason| tls_err(format!("{prefix}[{i}] {reason}")))
        })
        .collect()
}

fn non_empty_path(path: &Option<PathBuf>) -> Option<PathBuf> {
    path.clone().filter(|path| !path.as_os_str().is_empty())
}

fn validate_domain(raw: &str, allow_wildcard: bool) -> Result<String, &'static str> {
    let trimmed = raw.trim().trim_end_matches('.');
    if trimmed.is_empty() {
        return Err("cannot be empty");
    }
    let lowered = trimmed.to_ascii_lowercase();
    let host_part = if let Some(rest) = lowered.strip_prefix("*.") {
        if !allow_wildcard {
            return Err("wildcard domains are not supported by ACME HTTP-01");
        }
        if rest.is_empty() || !rest.contains('.') {
            return Err("wildcard domain must have at least two labels after *.");
        }
        rest
    } else if lowered.contains('*') {
        return Err("contains invalid wildcard placement");
    } else {
        lowered.as_str()
    };
    let valid = host_part.split('.').all(|label| {
        !label.is_empty()
            && !label.starts_with('-')
            && !label.ends_with('-')
            && label
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-')
    });
    if !valid {
        return Err("is not a valid DNS domain");
    }
    Ok(lowered)
}
