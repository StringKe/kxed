use super::super::super::http_connections::HttpTimeouts;
use super::super::limits::{
    DEFAULT_HTTP_IN_FLIGHT_BODY_BYTES, DEFAULT_HTTP_MAX_BODY_BYTES, DEFAULT_HTTP_MAX_IN_FLIGHT,
    MAX_HTTP_IN_FLIGHT_BODY_LIMIT, MAX_HTTP_TIMEOUT_LIMIT,
};
use super::{bounded_count, config_error, ConfigError, ConfigSection, ServerConfig};
use std::collections::BTreeMap;
use std::time::Duration;

#[derive(serde::Deserialize)]
pub(super) struct HttpNamedListenerSection {
    #[serde(default)]
    pub(super) bind: Option<String>,
    #[serde(default)]
    pub(super) max_body_bytes: Option<usize>,
}

#[derive(serde::Deserialize)]
pub(super) struct HttpListenerSection {
    pub(super) bind: String,
    #[serde(default)]
    pub(super) listeners: BTreeMap<String, HttpNamedListenerSection>,
    pub(super) max_in_flight: usize,
    pub(super) max_body_bytes: usize,
    max_in_flight_body_bytes: Option<usize>,
    #[serde(with = "kxed_duration")]
    body_idle_timeout: Duration,
    #[serde(with = "kxed_duration")]
    body_timeout: Duration,
    #[serde(with = "kxed_duration")]
    write_idle_timeout: Duration,
    #[serde(with = "kxed_duration")]
    handler_timeout: Duration,
    #[serde(with = "kxed_duration")]
    pub(super) slow_request_threshold: Duration,
    pub(super) access_log: super::super::EnabledSection,
    pub(super) allow_without_security: bool,
    pub(super) h2: super::h2::H2Section,
    pub(super) compression: super::compression::CompressionSection,
    pub(super) grpc: super::grpc::GrpcSection,
}

pub(super) fn defaults() -> serde_json::Value {
    serde_json::json!({
        "bind": "127.0.0.1:8080",
        "listeners": {},
        "max_in_flight": DEFAULT_HTTP_MAX_IN_FLIGHT,
        "max_body_bytes": DEFAULT_HTTP_MAX_BODY_BYTES,
        "max_in_flight_body_bytes": null,
        "body_idle_timeout": "30s",
        "body_timeout": "5m",
        "write_idle_timeout": "60s",
        "handler_timeout": "30s",
        "slow_request_threshold": "0s",
        "access_log": { "enabled": true },
        "allow_without_security": false,
        "h2": super::h2::defaults(),
        "compression": super::compression::defaults(),
        "grpc": super::grpc::defaults()
    })
}

impl HttpListenerSection {
    /// 小于单个请求的上限时满额请求永远拿不到预算，按配置错误 fail-closed。
    pub(super) fn in_flight_body_bytes(
        &self,
        max_body_bytes: usize,
        listener_max_body_bytes: usize,
        grpc_max_message_bytes: usize,
    ) -> Result<usize, ConfigError> {
        let single = max_body_bytes
            .max(listener_max_body_bytes)
            .max(grpc_max_message_bytes);
        let Some(configured) = self.max_in_flight_body_bytes else {
            return Ok(DEFAULT_HTTP_IN_FLIGHT_BODY_BYTES.max(single));
        };
        let budget = bounded_count(
            "http.max_in_flight_body_bytes",
            configured,
            MAX_HTTP_IN_FLIGHT_BODY_LIMIT,
        )?;
        if budget < single {
            return Err(config_error(
                ServerConfig::NAMESPACE,
                "http.max_in_flight_body_bytes must not be below http.max_body_bytes, http.listeners.<name>.max_body_bytes, or http.grpc.max_message_bytes",
            ));
        }
        Ok(budget)
    }

    pub(super) fn timeouts(&self) -> Result<HttpTimeouts, ConfigError> {
        for (name, timeout) in [
            ("body_idle_timeout", self.body_idle_timeout),
            ("body_timeout", self.body_timeout),
            ("write_idle_timeout", self.write_idle_timeout),
            ("handler_timeout", self.handler_timeout),
        ] {
            if timeout.is_zero() || timeout > MAX_HTTP_TIMEOUT_LIMIT {
                return Err(config_error(
                    ServerConfig::NAMESPACE,
                    format!("http.{name} must be positive and at most {MAX_HTTP_TIMEOUT_LIMIT:?}"),
                ));
            }
        }
        if self.body_idle_timeout > self.body_timeout {
            return Err(config_error(
                ServerConfig::NAMESPACE,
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
