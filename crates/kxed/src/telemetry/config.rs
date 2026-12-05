use kxed_core::{ConfigError, ConfigSection, ExposeSecret, SecretString};
use std::collections::BTreeMap;
use std::time::Duration;

/// `telemetry` namespace：OTLP 导出 traces 与 HTTP 指标；字段在 feature 关闭时照常反序列化，`otlp.enabled` 才要求编译了 otel，所以配置了导出却没编进来的进程启动失败而不是静默不导出。
#[derive(serde::Deserialize)]
pub(crate) struct TelemetryConfig {
    service_name: Option<String>,
    otlp: OtlpSection,
    traces: TracesSection,
    metrics: MetricsSection,
    logs: LogsSection,
}

#[derive(serde::Deserialize)]
struct LogsSection {
    enabled: bool,
    level: String,
}

#[derive(serde::Deserialize)]
struct OtlpSection {
    enabled: bool,
    endpoint: String,
    protocol: OtlpProtocol,
    #[serde(with = "kxed_duration")]
    timeout: Duration,
    #[serde(default)]
    headers: BTreeMap<String, SecretString>,
}

#[derive(serde::Deserialize)]
struct TracesSection {
    enabled: bool,
    sample_ratio: f64,
}

#[derive(serde::Deserialize)]
struct MetricsSection {
    enabled: bool,
    #[serde(with = "kxed_duration")]
    interval: Duration,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Deserialize)]
pub(crate) enum OtlpProtocol {
    #[serde(rename = "http/protobuf")]
    HttpProtobuf,
    #[serde(rename = "http/json")]
    HttpJson,
}

/// 校验后的导出设置；`traces` 为采样比例，`metrics` 为导出周期，`logs` 为最低导出级别，`None` 表示该信号不导出。
#[cfg_attr(not(feature = "otel"), allow(dead_code))]
#[derive(Clone)]
pub(crate) struct TelemetrySettings {
    pub(crate) service_name: String,
    pub(crate) service_instance_id: String,
    pub(crate) endpoint: String,
    pub(crate) protocol: OtlpProtocol,
    pub(crate) timeout: Duration,
    pub(crate) headers: Vec<(String, SecretString)>,
    pub(crate) traces: Option<f64>,
    pub(crate) metrics: Option<Duration>,
    pub(crate) logs: Option<tracing::Level>,
}

kxed_core::config_section!(TelemetryConfig, secret_keys = ["otlp.headers"]);

impl ConfigSection for TelemetryConfig {
    const NAMESPACE: &'static str = "telemetry";

    fn defaults() -> serde_json::Value {
        serde_json::json!({
            "service_name": null,
            "otlp": {
                "enabled": false,
                "endpoint": "http://127.0.0.1:4318",
                "protocol": "http/protobuf",
                "timeout": "10s"
            },
            "traces": { "enabled": true, "sample_ratio": 1.0 },
            "metrics": { "enabled": true, "interval": "60s" },
            "logs": { "enabled": false, "level": "info" }
        })
    }

    fn validate(&self) -> Result<(), ConfigError> {
        self.settings().map(|_| ())
    }
}

impl TelemetryConfig {
    pub(crate) fn settings(&self) -> Result<Option<TelemetrySettings>, ConfigError> {
        // 级别拼错时即使导出关闭也拒绝，打开导出的那次部署不会才第一次发现。
        let logs_level = self
            .logs
            .level
            .parse::<tracing::Level>()
            .map_err(|_| error("logs.level must be one of trace, debug, info, warn, error"))?;
        if !self.otlp.enabled {
            return Ok(None);
        }
        if !cfg!(feature = "otel") {
            return Err(error("otlp.enabled requires kxed built with feature otel"));
        }
        let service_name = self
            .service_name
            .as_deref()
            .map(str::trim)
            .filter(|name| !name.is_empty())
            .ok_or_else(|| error("service_name is required when otlp.enabled = true"))?;
        let endpoint = endpoint(&self.otlp.endpoint)?;
        if !(Duration::from_millis(100)..=Duration::from_secs(60)).contains(&self.otlp.timeout) {
            return Err(error("otlp.timeout must be between 100ms and 60s"));
        }
        let headers = self
            .otlp
            .headers
            .iter()
            .map(|(name, value)| {
                let valid = axum::http::HeaderName::from_bytes(name.as_bytes()).is_ok()
                    && axum::http::HeaderValue::from_str(value.expose_secret()).is_ok();
                if valid {
                    Ok((name.clone(), value.clone()))
                } else {
                    Err(error(
                        "otlp.headers must contain valid HTTP header names and values",
                    ))
                }
            })
            .collect::<Result<Vec<_>, _>>()?;
        let ratio = self.traces.sample_ratio;
        if !(0.0..=1.0).contains(&ratio) {
            return Err(error("traces.sample_ratio must be between 0 and 1"));
        }
        let interval = self.metrics.interval;
        if !(Duration::from_secs(5)..=Duration::from_secs(3600)).contains(&interval) {
            return Err(error("metrics.interval must be between 5s and 1h"));
        }
        if !self.traces.enabled && !self.metrics.enabled && !self.logs.enabled {
            return Err(error(
                "otlp.enabled requires traces.enabled, metrics.enabled or logs.enabled",
            ));
        }
        Ok(Some(TelemetrySettings {
            service_name: service_name.to_owned(),
            service_instance_id: resolve_service_instance_id(),
            endpoint,
            protocol: self.otlp.protocol,
            timeout: self.otlp.timeout,
            headers,
            traces: self.traces.enabled.then_some(ratio),
            metrics: self.metrics.enabled.then_some(interval),
            logs: self.logs.enabled.then_some(logs_level),
        }))
    }
}

/// collector 基地址，`/v1/traces` 与 `/v1/metrics` 由导出时拼上；URL 可能带凭据，错误不回显。
fn endpoint(value: &str) -> Result<String, ConfigError> {
    let invalid = || error("otlp.endpoint must be an http:// or https:// URL");
    let uri = value
        .trim()
        .parse::<axum::http::Uri>()
        .map_err(|_| invalid())?;
    let scheme_ok = matches!(uri.scheme_str(), Some("http" | "https"));
    if !scheme_ok || uri.authority().is_none() || uri.query().is_some() {
        return Err(invalid());
    }
    Ok(value.trim().trim_end_matches('/').to_owned())
}

fn error(message: impl Into<String>) -> ConfigError {
    ConfigError::Section {
        namespace: TelemetryConfig::NAMESPACE,
        message: message.into(),
    }
}

/// 优先从 `OTEL_RESOURCE_ATTRIBUTES` 读取 `service.instance.id`，缺失或为空时回落到进程级稳定 UUID v4，
/// 确保多副本同名进程推送到同一 OTLP 管线时遵循 OTel Single Writer 规范。
pub(crate) fn resolve_service_instance_id() -> String {
    let env_value = std::env::var("OTEL_RESOURCE_ATTRIBUTES").ok();
    resolve_service_instance_id_from(env_value.as_deref())
}

pub(crate) fn resolve_service_instance_id_from(otel_resource_attributes: Option<&str>) -> String {
    if let Some(id) = otel_resource_attributes.and_then(parse_instance_id) {
        return id.to_owned();
    }
    process_instance_id().to_owned()
}

fn parse_instance_id(attributes: &str) -> Option<&str> {
    attributes.split(',').find_map(|entry| {
        let (key, value) = entry.split_once('=')?;
        (key.trim() == "service.instance.id")
            .then_some(value.trim())
            .filter(|value| !value.is_empty())
    })
}

fn process_instance_id() -> &'static str {
    static ID: std::sync::LazyLock<String> = std::sync::LazyLock::new(generate_uuid_v4);
    ID.as_str()
}

fn generate_uuid_v4() -> String {
    use std::hash::{BuildHasher, RandomState};
    let mut hasher = blake3::Hasher::new_derive_key("kxed.telemetry.service.instance.id.v1");
    hasher.update(
        &RandomState::new()
            .hash_one(std::process::id())
            .to_le_bytes(),
    );
    hasher.update(&RandomState::new().hash_one(0_u8).to_le_bytes());
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default();
    hasher.update(&now.as_nanos().to_le_bytes());
    let mut bytes = [0_u8; 16];
    bytes.copy_from_slice(&hasher.finalize().as_bytes()[..16]);
    bytes[6] = (bytes[6] & 0x0f) | 0x40;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    format!(
        "{:02x}{:02x}{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}{:02x}{:02x}{:02x}{:02x}",
        bytes[0],
        bytes[1],
        bytes[2],
        bytes[3],
        bytes[4],
        bytes[5],
        bytes[6],
        bytes[7],
        bytes[8],
        bytes[9],
        bytes[10],
        bytes[11],
        bytes[12],
        bytes[13],
        bytes[14],
        bytes[15],
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn is_uuid_v4(s: &str) -> bool {
        let b = s.as_bytes();
        b.len() == 36
            && b[8] == b'-'
            && b[13] == b'-'
            && b[18] == b'-'
            && b[23] == b'-'
            && b[14] == b'4'
            && matches!(b[19], b'8' | b'9' | b'a' | b'b')
            && b.iter()
                .enumerate()
                .all(|(i, c)| matches!(i, 8 | 13 | 18 | 23) || c.is_ascii_hexdigit())
    }

    #[test]
    fn proptest_service_instance_id_parses_env_or_falls_back_to_stable_uuid_v4() {
        let fallback = resolve_service_instance_id_from(None);
        assert!(
            is_uuid_v4(&fallback),
            "fallback must be UUID v4: {fallback}"
        );

        let mut state: u64 = 0x9549_7923_0001;
        let mut next = || {
            state = state.wrapping_add(0x9e37_79b9_7f4a_7c15);
            let mut z = state;
            z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
            z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
            z ^ (z >> 31)
        };

        let keys = [
            "service.instance.id",
            "service.name",
            "deployment.environment",
            "host.name",
            "service.instance.id.extra",
        ];
        for case in 0..160u64 {
            let n = (next() % 6) as usize;
            let mut parts = Vec::with_capacity(n);
            let mut expected: Option<String> = None;
            for _ in 0..n {
                let k = keys[(next() as usize) % keys.len()];
                let pad_l = if next() & 1 == 1 { " " } else { "" };
                let pad_r = if next() & 1 == 1 { " " } else { "" };
                let val = if next() % 4 == 0 {
                    String::new()
                } else {
                    format!("node-{:x}", next() & 0xffff)
                };
                if expected.is_none() && k == "service.instance.id" && !val.is_empty() {
                    expected = Some(val.clone());
                }
                parts.push(format!("{pad_l}{k}{pad_r}={pad_l}{val}{pad_r}"));
            }
            let raw = parts.join(",");
            let actual = resolve_service_instance_id_from(Some(&raw));
            match expected {
                Some(exp) => assert_eq!(actual, exp, "case={case} raw={raw:?}"),
                None => assert_eq!(actual, fallback, "case={case} raw={raw:?}"),
            }
        }
    }
}
