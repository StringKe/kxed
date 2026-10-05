use super::{bounded_duration, config_error, ConfigError, ConfigSection, ServerSection};
use std::path::PathBuf;
use std::time::Duration;

/// management 端口不在其中：kubelet 与本机探针始终走明文。
#[derive(serde::Deserialize)]
pub(super) struct TlsSection {
    enabled: bool,
    cert_path: Option<PathBuf>,
    key_path: Option<PathBuf>,
    #[serde(with = "humantime_serde")]
    reload_interval: Duration,
    #[serde(with = "humantime_serde")]
    handshake_timeout: Duration,
    min_version: TlsVersion,
    listeners: TlsListeners,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Deserialize)]
pub(crate) enum TlsVersion {
    #[serde(rename = "1.2")]
    Tls12,
    #[serde(rename = "1.3")]
    Tls13,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Deserialize)]
pub(crate) struct TlsListeners {
    pub(crate) http: bool,
    pub(crate) websocket: bool,
    pub(crate) tcp: bool,
}

#[derive(Clone, Debug)]
#[cfg_attr(not(any(feature = "tls", feature = "tls-ring")), allow(dead_code))]
pub(crate) struct TlsSettings {
    pub(crate) cert_path: PathBuf,
    pub(crate) key_path: PathBuf,
    pub(crate) reload_interval: Duration,
    pub(crate) handshake_timeout: Duration,
    pub(crate) min_version: TlsVersion,
    pub(crate) listeners: TlsListeners,
}

#[cfg_attr(not(any(feature = "tls", feature = "tls-ring")), allow(dead_code))]
impl TlsSettings {
    pub(crate) fn tls13_only(&self) -> bool {
        self.min_version == TlsVersion::Tls13
    }
}

pub(super) fn defaults() -> serde_json::Value {
    serde_json::json!({
        "enabled": false,
        "cert_path": null,
        "key_path": null,
        "reload_interval": "30s",
        "handshake_timeout": "10s",
        "min_version": "1.2",
        "listeners": { "http": true, "websocket": true, "tcp": false }
    })
}

impl TlsSection {
    pub(super) fn settings(&self) -> Result<Option<TlsSettings>, ConfigError> {
        if !self.enabled {
            return Ok(None);
        }
        if !cfg!(any(feature = "tls", feature = "tls-ring")) {
            return Err(config_error(
                ServerSection::NAMESPACE,
                "tls.enabled requires kxed built with feature tls or tls-ring",
            ));
        }
        let required = |key: &str, path: &Option<PathBuf>| {
            path.clone()
                .filter(|path| !path.as_os_str().is_empty())
                .ok_or_else(|| {
                    config_error(
                        ServerSection::NAMESPACE,
                        format!("tls.{key} is required when tls.enabled = true"),
                    )
                })
        };
        Ok(Some(TlsSettings {
            cert_path: required("cert_path", &self.cert_path)?,
            key_path: required("key_path", &self.key_path)?,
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
            listeners: self.listeners,
        }))
    }
}
