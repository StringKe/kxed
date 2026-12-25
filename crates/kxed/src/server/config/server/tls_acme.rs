use super::{ConfigError, bounded_duration, tls_err, validate_domains};
use std::fmt;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::time::Duration;

const MAX_ACME_RENEW_BEFORE: Duration = Duration::from_secs(365 * 24 * 60 * 60);
const MAX_ACME_DNS_PROPAGATION_WAIT: Duration = Duration::from_secs(5 * 60);

#[derive(serde::Deserialize)]
pub(super) struct AcmeSection {
    enabled: bool,
    domains: Vec<String>,
    email: Option<String>,
    directory: String,
    cache_dir: PathBuf,
    #[serde(with = "kxed_duration")]
    renew_before: Duration,
    challenge: AcmeChallenge,
    dns: AcmeDnsSection,
}

#[derive(serde::Deserialize)]
struct AcmeDnsSection {
    provider: Option<String>,
    api_token: Option<String>,
    zone_id: Option<String>,
    api_base_url: Option<String>,
    webhook_url: Option<String>,
    aws_access_key_id: Option<String>,
    aws_secret_access_key: Option<String>,
    aws_session_token: Option<String>,
    aws_region: Option<String>,
    #[serde(with = "kxed_duration")]
    propagation_wait: Duration,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Deserialize)]
#[cfg_attr(not(feature = "tls-acme"), allow(dead_code))]
pub(crate) enum AcmeChallenge {
    #[default]
    #[serde(rename = "http-01")]
    Http01,
    #[serde(rename = "dns-01")]
    Dns01,
}

#[cfg_attr(not(feature = "tls-acme"), allow(dead_code))]
impl AcmeChallenge {
    pub(crate) fn is_dns01(self) -> bool {
        matches!(self, Self::Dns01)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(not(feature = "tls-acme"), allow(dead_code))]
pub(crate) enum AcmeDnsProvider {
    Cloudflare,
    Webhook,
    Route53,
}

#[cfg_attr(not(feature = "tls-acme"), allow(dead_code))]
impl AcmeDnsProvider {
    pub(crate) fn is_cloudflare(self) -> bool {
        matches!(self, Self::Cloudflare)
    }

    pub(crate) fn is_route53(self) -> bool {
        matches!(self, Self::Route53)
    }
}

#[derive(Clone, PartialEq, Eq)]
#[cfg_attr(not(feature = "tls-acme"), allow(dead_code))]
pub(crate) struct AcmeDnsSettings {
    pub(crate) provider: AcmeDnsProvider,
    pub(crate) api_token: Option<String>,
    pub(crate) zone_id: Option<String>,
    pub(crate) api_base_url: Option<String>,
    pub(crate) webhook_url: Option<String>,
    pub(crate) aws_access_key_id: Option<String>,
    pub(crate) aws_secret_access_key: Option<String>,
    pub(crate) aws_session_token: Option<String>,
    pub(crate) aws_region: Option<String>,
    pub(crate) propagation_wait: Duration,
}

impl fmt::Debug for AcmeDnsSettings {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AcmeDnsSettings")
            .field("provider", &self.provider)
            .field("api_token", &self.api_token.as_ref().map(|_| "<redacted>"))
            .field("zone_id", &self.zone_id)
            .field("api_base_url", &self.api_base_url)
            .field("webhook_url", &self.webhook_url)
            .field(
                "aws_access_key_id",
                &self.aws_access_key_id.as_ref().map(|_| "<redacted>"),
            )
            .field(
                "aws_secret_access_key",
                &self.aws_secret_access_key.as_ref().map(|_| "<redacted>"),
            )
            .field(
                "aws_session_token",
                &self.aws_session_token.as_ref().map(|_| "<redacted>"),
            )
            .field("aws_region", &self.aws_region)
            .field("propagation_wait", &self.propagation_wait)
            .finish()
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(not(feature = "tls-acme"), allow(dead_code))]
pub(crate) struct AcmeSettings {
    pub(crate) domains: Vec<String>,
    pub(crate) email: Option<String>,
    pub(crate) directory: String,
    pub(crate) cache_dir: PathBuf,
    pub(crate) renew_before: Duration,
    pub(crate) challenge: AcmeChallenge,
    pub(crate) dns: Option<AcmeDnsSettings>,
}

pub(super) fn defaults() -> serde_json::Value {
    serde_json::json!({
        "enabled": false,
        "domains": [],
        "email": null,
        "directory": "letsencrypt",
        "cache_dir": "acme-cache",
        "renew_before": "30d",
        "challenge": "http-01",
        "dns": {
            "provider": null,
            "api_token": null,
            "zone_id": null,
            "api_base_url": null,
            "webhook_url": null,
            "aws_access_key_id": null,
            "aws_secret_access_key": null,
            "aws_session_token": null,
            "aws_region": null,
            "propagation_wait": "10s"
        }
    })
}

impl AcmeSection {
    pub(super) fn settings(
        &self,
        redirect: Option<SocketAddr>,
    ) -> Result<Option<AcmeSettings>, ConfigError> {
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
        let allow_wildcard = self.challenge == AcmeChallenge::Dns01;
        let domains = validate_domains(&self.domains, "tls.acme.domains", allow_wildcard)?;
        let dns = match self.challenge {
            AcmeChallenge::Http01 => {
                if redirect.is_none() {
                    return Err(tls_err(
                        "tls.acme.enabled requires server.tls.http_redirect_bind for HTTP-01 challenges",
                    ));
                }
                None
            }
            AcmeChallenge::Dns01 => Some(self.dns.settings()?),
        };
        let email = match &self.email {
            Some(raw) if raw.trim().is_empty() => {
                return Err(tls_err("tls.acme.email cannot be empty"));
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
            challenge: self.challenge,
            dns,
        }))
    }
}

impl AcmeDnsSection {
    fn settings(&self) -> Result<AcmeDnsSettings, ConfigError> {
        let provider_raw = trimmed_non_empty(self.provider.as_deref()).ok_or_else(|| {
            tls_err("tls.acme.dns.provider is required when tls.acme.challenge = \"dns-01\"")
        })?;
        let provider = match provider_raw.to_ascii_lowercase().as_str() {
            "cloudflare" => AcmeDnsProvider::Cloudflare,
            "webhook" => AcmeDnsProvider::Webhook,
            "route53" => AcmeDnsProvider::Route53,
            _ => {
                return Err(tls_err(
                    "tls.acme.dns.provider must be \"cloudflare\", \"webhook\", or \"route53\"",
                ));
            }
        };
        let api_token = trimmed_non_empty(self.api_token.as_deref()).map(str::to_owned);
        let zone_id = trimmed_non_empty(self.zone_id.as_deref()).map(str::to_owned);
        let api_base_url = trimmed_non_empty(self.api_base_url.as_deref())
            .map(|raw| {
                validate_http_url(raw, true)
                    .map_err(|reason| tls_err(format!("tls.acme.dns.api_base_url {reason}")))
            })
            .transpose()?;
        let webhook_url = trimmed_non_empty(self.webhook_url.as_deref())
            .map(|raw| {
                validate_http_url(raw, false)
                    .map_err(|reason| tls_err(format!("tls.acme.dns.webhook_url {reason}")))
            })
            .transpose()?;
        let aws_access_key_id =
            trimmed_non_empty(self.aws_access_key_id.as_deref()).map(str::to_owned);
        let aws_secret_access_key =
            trimmed_non_empty(self.aws_secret_access_key.as_deref()).map(str::to_owned);
        let aws_session_token =
            trimmed_non_empty(self.aws_session_token.as_deref()).map(str::to_owned);
        let aws_region = trimmed_non_empty(self.aws_region.as_deref()).map(str::to_owned);

        match provider {
            AcmeDnsProvider::Cloudflare => {
                if api_token.is_none() {
                    return Err(tls_err(
                        "tls.acme.dns.api_token is required when tls.acme.dns.provider = \"cloudflare\"",
                    ));
                }
            }
            AcmeDnsProvider::Webhook => {
                if webhook_url.is_none() {
                    return Err(tls_err(
                        "tls.acme.dns.webhook_url is required when tls.acme.dns.provider = \"webhook\"",
                    ));
                }
            }
            AcmeDnsProvider::Route53 => {
                if !cfg!(feature = "tls-acme-route53") {
                    return Err(tls_err(
                        "tls.acme.dns.provider = \"route53\" requires kxed built with feature tls-acme-route53",
                    ));
                }
                if aws_access_key_id.is_some() != aws_secret_access_key.is_some() {
                    return Err(tls_err(
                        "tls.acme.dns.aws_access_key_id and aws_secret_access_key must be set together",
                    ));
                }
            }
        }

        let propagation_wait = bounded_duration(
            "tls.acme.dns.propagation_wait",
            self.propagation_wait,
            Duration::ZERO,
            MAX_ACME_DNS_PROPAGATION_WAIT,
        )?;

        Ok(AcmeDnsSettings {
            provider,
            api_token,
            zone_id,
            api_base_url,
            webhook_url,
            aws_access_key_id,
            aws_secret_access_key,
            aws_session_token,
            aws_region,
            propagation_wait,
        })
    }
}

fn trimmed_non_empty(raw: Option<&str>) -> Option<&str> {
    raw.map(str::trim).filter(|s| !s.is_empty())
}

fn validate_http_url(raw: &str, strip_trailing_slash: bool) -> Result<String, &'static str> {
    let uri: hyper::Uri = raw.parse().map_err(|_| "must be a valid http(s):// URL")?;
    let scheme = uri.scheme_str().unwrap_or_default();
    if !matches!(scheme, "http" | "https") {
        return Err("must use http:// or https://");
    }
    if uri.host().is_none_or(str::is_empty) {
        return Err("must include a host");
    }
    if strip_trailing_slash {
        Ok(raw.trim_end_matches('/').to_owned())
    } else {
        Ok(raw.to_owned())
    }
}
