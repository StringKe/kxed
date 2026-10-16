use super::super::super::http_connections::HTTP_CONNECTION_BUFFER_BYTES;
use super::ServerConfig;
use super::{bounded_count, bounded_duration, config_error, ConfigError, ConfigSection};
use std::time::Duration;

const MAX_WINDOW_BYTES: usize = 16 * 1024 * 1024;

#[derive(serde::Deserialize)]
pub(super) struct H2Section {
    enabled: bool,
    h2c: bool,
    max_concurrent_streams: usize,
    max_header_list_size: usize,
    initial_stream_window_size: usize,
    max_send_buffer_bytes: usize,
    #[serde(with = "humantime_serde")]
    keep_alive_interval: Duration,
    #[serde(with = "humantime_serde")]
    keep_alive_timeout: Duration,
    #[serde(with = "humantime_serde")]
    idle_timeout: Duration,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct H2Settings {
    pub(crate) h2c: bool,
    pub(crate) max_concurrent_streams: u32,
    pub(crate) max_header_list_size: u32,
    pub(crate) initial_stream_window_size: u32,
    pub(crate) max_send_buffer_bytes: usize,
    pub(crate) keep_alive_interval: Duration,
    pub(crate) keep_alive_timeout: Duration,
    pub(crate) idle_timeout: Duration,
}

pub(super) fn defaults() -> serde_json::Value {
    serde_json::json!({
        "enabled": false,
        "h2c": false,
        "max_concurrent_streams": 128,
        "max_header_list_size": HTTP_CONNECTION_BUFFER_BYTES,
        "initial_stream_window_size": 1024 * 1024,
        "max_send_buffer_bytes": 1024 * 1024,
        "keep_alive_interval": "20s",
        "keep_alive_timeout": "20s",
        "idle_timeout": "60s"
    })
}

impl H2Section {
    pub(super) fn settings(&self) -> Result<Option<H2Settings>, ConfigError> {
        if !self.enabled {
            if self.h2c {
                return Err(error("http.h2.h2c requires http.h2.enabled = true"));
            }
            return Ok(None);
        }
        if !cfg!(feature = "http2") {
            return Err(error(
                "http.h2.enabled requires kxed built with feature http2",
            ));
        }
        let window = |key: &str, value: usize, min: usize| {
            if (min..=MAX_WINDOW_BYTES).contains(&value) {
                Ok(value)
            } else {
                Err(error(format!(
                    "http.h2.{key} must be in {min}..={MAX_WINDOW_BYTES}"
                )))
            }
        };
        let seconds = |key: &str, value: Duration, max_secs: u64| {
            let min = Duration::from_secs(1);
            bounded_duration(key, value, min, Duration::from_secs(max_secs))
        };
        Ok(Some(H2Settings {
            h2c: self.h2c,
            max_concurrent_streams: narrow(bounded_count(
                "http.h2.max_concurrent_streams",
                self.max_concurrent_streams,
                1024,
            )?),
            max_header_list_size: narrow(window(
                "max_header_list_size",
                self.max_header_list_size,
                1024,
            )?),
            initial_stream_window_size: narrow(window(
                "initial_stream_window_size",
                self.initial_stream_window_size,
                65_535,
            )?),
            max_send_buffer_bytes: window(
                "max_send_buffer_bytes",
                self.max_send_buffer_bytes,
                16 * 1024,
            )?,
            keep_alive_interval: seconds(
                "http.h2.keep_alive_interval",
                self.keep_alive_interval,
                3600,
            )?,
            keep_alive_timeout: seconds(
                "http.h2.keep_alive_timeout",
                self.keep_alive_timeout,
                3600,
            )?,
            idle_timeout: seconds("http.h2.idle_timeout", self.idle_timeout, 24 * 3600)?,
        }))
    }
}

/// 上界都远小于 `u32::MAX`，范围检查之后的收窄不会截断。
fn narrow(value: usize) -> u32 {
    u32::try_from(value).expect("bounded HTTP/2 setting fits u32")
}

fn error(message: impl Into<String>) -> ConfigError {
    config_error(ServerConfig::NAMESPACE, message)
}
