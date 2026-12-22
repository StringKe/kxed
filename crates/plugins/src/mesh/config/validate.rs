use super::{
    MeshConfig, MeshDialMode, DEFAULT_MAX_FRAME_BYTES, MAX_INSTANCE_ID_BYTES, MAX_PEER_CONNECTIONS,
    MAX_PEER_TOTAL_CONNECTIONS, MIN_FRAME_BYTES, MIN_PSK_BYTES,
};
use crate::mesh::guard::IpAllowlist;
use crate::mesh::transport::validate_tls_ca_pem;
use kxed_core::{ConfigError, ConfigSection, ExposeSecret};

impl MeshConfig {
    pub(super) fn validate_section(&self) -> Result<(), ConfigError> {
        if !self.enabled {
            return Ok(());
        }
        if !kxed_core::is_path_rule(&self.path) || self.path == "/" {
            return Err(config_err(
                "path must be a non-root canonical path starting with '/' without trailing slash, dot segments, or percent escapes",
            ));
        }
        let bound_addr = self.parsed_bind()?;
        if bound_addr.is_none() && self.peers.is_empty() {
            return Err(config_err(
                "bind or at least one peer in peers is required when mesh is enabled",
            ));
        }
        self.validate_tls(bound_addr.is_some())?;
        self.validate_keys()?;
        self.validate_timeouts_and_limits()?;
        self.validate_instance_id()?;
        if let Err(msg) = IpAllowlist::parse(&self.allow_ips) {
            return Err(config_err(msg));
        }
        if let Some(ca_pem) = &self.tls_ca_pem {
            validate_tls_ca_pem(ca_pem).map_err(config_err)?;
        }
        self.validate_peers()
    }

    fn validate_tls(&self, has_bind: bool) -> Result<(), ConfigError> {
        if self.tls.enabled {
            let cert_ok = self.tls.cert_path.as_deref().is_some_and(|p| {
                !p.as_os_str().is_empty() && !p.to_string_lossy().trim().is_empty()
            });
            if !cert_ok {
                return Err(config_err(
                    "tls.cert_path must be non-empty when tls.enabled is true",
                ));
            }
            let key_ok = self.tls.key_path.as_deref().is_some_and(|p| {
                !p.as_os_str().is_empty() && !p.to_string_lossy().trim().is_empty()
            });
            if !key_ok {
                return Err(config_err(
                    "tls.key_path must be non-empty when tls.enabled is true",
                ));
            }
        }
        if self.require_tls && has_bind && !self.tls.enabled {
            return Err(config_err(
                "tls.enabled must be true when require_tls is enabled and bind is configured",
            ));
        }
        Ok(())
    }

    fn validate_keys(&self) -> Result<(), ConfigError> {
        let Some(psk) = &self.psk else {
            return Err(config_err("psk is required when mesh is enabled"));
        };
        if psk.expose_secret().len() < MIN_PSK_BYTES {
            return Err(config_err(format!(
                "psk must be at least {MIN_PSK_BYTES} bytes"
            )));
        }
        for (idx, prev) in self.previous_psks.iter().enumerate() {
            if prev.expose_secret().len() < MIN_PSK_BYTES {
                return Err(config_err(format!(
                    "previous_psks[{idx}] must be at least {MIN_PSK_BYTES} bytes"
                )));
            }
        }
        Ok(())
    }

    fn validate_timeouts_and_limits(&self) -> Result<(), ConfigError> {
        for (name, value) in [
            ("dial_timeout", self.dial_timeout),
            ("handshake_timeout", self.handshake_timeout),
            ("heartbeat_interval", self.heartbeat_interval),
            ("reconnect_backoff", self.reconnect_backoff),
            ("default_call_timeout", self.default_call_timeout),
            ("dns_refresh_interval", self.dns_refresh_interval),
        ] {
            if value.is_zero() {
                return Err(config_err(format!("{name} must be greater than zero")));
            }
        }
        if !(MIN_FRAME_BYTES..=DEFAULT_MAX_FRAME_BYTES).contains(&self.max_frame_bytes) {
            return Err(config_err(format!(
                "max_frame_bytes must be between {MIN_FRAME_BYTES} and {DEFAULT_MAX_FRAME_BYTES}"
            )));
        }
        if self.max_in_flight == 0 || self.max_connections == 0 || self.stream_initial_credits == 0
        {
            return Err(config_err(
                "max_in_flight, max_connections and stream_initial_credits must be greater than zero",
            ));
        }
        Ok(())
    }

    fn validate_instance_id(&self) -> Result<(), ConfigError> {
        let Some(trimmed) = self
            .instance_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        else {
            return Ok(());
        };
        if trimmed.len() > MAX_INSTANCE_ID_BYTES {
            return Err(config_err(format!(
                "instance_id length must be between 1 and {MAX_INSTANCE_ID_BYTES} bytes"
            )));
        }
        if !trimmed
            .bytes()
            .all(|b| b.is_ascii_graphic() && !matches!(b, b'"' | b'\'' | b'$'))
        {
            return Err(config_err(
                "instance_id must contain only printable non-whitespace ASCII characters excluding '\"', '\\'', and '$'",
            ));
        }
        Ok(())
    }

    fn validate_peers(&self) -> Result<(), ConfigError> {
        for (slug, peer) in &self.peers {
            if slug.trim().is_empty() {
                return Err(config_err("peers key must not be empty"));
            }
            if peer.connections == 0 || peer.connections > MAX_PEER_CONNECTIONS {
                return Err(config_err(format!(
                    "peers.{slug}.connections must be between 1 and {MAX_PEER_CONNECTIONS}"
                )));
            }
            if peer.dial_mode == MeshDialMode::All
                && peer.urls.len().saturating_mul(peer.connections) > MAX_PEER_TOTAL_CONNECTIONS
            {
                return Err(config_err(format!(
                    "peers.{slug} static urls ({}) * connections ({}) exceeds MAX_PEER_TOTAL_CONNECTIONS ({MAX_PEER_TOTAL_CONNECTIONS})",
                    peer.urls.len(),
                    peer.connections
                )));
            }
            for url in &peer.urls {
                if !url.starts_with("ws://") && !url.starts_with("wss://") {
                    return Err(config_err(format!(
                        "peers.{slug}.urls entry must start with ws:// or wss://"
                    )));
                }
                if self.require_tls && url.starts_with("ws://") {
                    return Err(config_err(format!(
                        "peers.{slug}.urls entry must use wss:// when require_tls is enabled"
                    )));
                }
            }
        }
        Ok(())
    }
}

pub(super) fn config_err(message: impl Into<String>) -> ConfigError {
    ConfigError::section(MeshConfig::NAMESPACE, message)
}
