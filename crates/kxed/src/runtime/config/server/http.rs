use super::super::super::http_connections::HttpTimeouts;
use super::super::limits::{
    DEFAULT_HTTP_MAX_BODY_BYTES, DEFAULT_HTTP_MAX_IN_FLIGHT, MAX_HTTP_TIMEOUT_LIMIT,
};
use super::{config_error, ConfigError, ConfigSection, ServerSection};
use std::time::Duration;

#[derive(serde::Deserialize)]
pub(super) struct HttpListenerSection {
    pub(super) bind: String,
    pub(super) max_in_flight: usize,
    pub(super) max_body_bytes: usize,
    #[serde(with = "humantime_serde")]
    body_idle_timeout: Duration,
    #[serde(with = "humantime_serde")]
    body_timeout: Duration,
    #[serde(with = "humantime_serde")]
    write_idle_timeout: Duration,
    #[serde(with = "humantime_serde")]
    handler_timeout: Duration,
    pub(super) allow_without_security: bool,
    pub(super) h2: super::h2::H2Section,
    pub(super) compression: super::compression::CompressionSection,
    pub(super) grpc: super::grpc::GrpcSection,
}

pub(super) fn defaults() -> serde_json::Value {
    serde_json::json!({
        "bind": "127.0.0.1:8080",
        "max_in_flight": DEFAULT_HTTP_MAX_IN_FLIGHT,
        "max_body_bytes": DEFAULT_HTTP_MAX_BODY_BYTES,
        "body_idle_timeout": "30s",
        "body_timeout": "5m",
        "write_idle_timeout": "60s",
        "handler_timeout": "30s",
        "allow_without_security": false,
        "h2": super::h2::defaults(),
        "compression": super::compression::defaults(),
        "grpc": super::grpc::defaults()
    })
}

impl HttpListenerSection {
    pub(super) fn timeouts(&self) -> Result<HttpTimeouts, ConfigError> {
        for (name, timeout) in [
            ("body_idle_timeout", self.body_idle_timeout),
            ("body_timeout", self.body_timeout),
            ("write_idle_timeout", self.write_idle_timeout),
            ("handler_timeout", self.handler_timeout),
        ] {
            if timeout.is_zero() || timeout > MAX_HTTP_TIMEOUT_LIMIT {
                return Err(config_error(
                    ServerSection::NAMESPACE,
                    format!("http.{name} must be positive and at most {MAX_HTTP_TIMEOUT_LIMIT:?}"),
                ));
            }
        }
        if self.body_idle_timeout > self.body_timeout {
            return Err(config_error(
                ServerSection::NAMESPACE,
                "http.body_idle_timeout must not exceed http.body_timeout",
            ));
        }
        Ok(HttpTimeouts {
            body_idle: self.body_idle_timeout,
            body_total: self.body_timeout,
            write_idle: self.write_idle_timeout,
            handler: self.handler_timeout,
        })
    }
}
