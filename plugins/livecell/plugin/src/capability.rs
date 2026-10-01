//! `GET /_livecell` 的能力发现体：协议版本、可用传输与浏览器必须遵守的限额。

use kxed_core::plugin::PluginResult;
use kxed_core::ConfigRepository;
use kxed_livecell::{LivecellLimits, PROTOCOL_VERSION};
use std::time::Duration;

const DEFAULT_BODY_IDLE_TIMEOUT: Duration = Duration::from_secs(30);
const DEFAULT_BODY_TIMEOUT: Duration = Duration::from_secs(300);
const UPLOAD_IDLE_MARGIN: Duration = Duration::from_secs(10);
const UPLOAD_RESPONSE_MARGIN: Duration = Duration::from_secs(30);

/// 浏览器上传的两段期限：发送期无进展的空闲上限，与字节交完后等待响应的上限。
/// 两者都比服务端读 body 的期限多一段余量，浏览器不会先于服务端放弃。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct UploadDeadlines {
    idle: Duration,
    response: Duration,
}

impl UploadDeadlines {
    fn from_body_timeouts(body_idle: Duration, body_total: Duration) -> Self {
        Self {
            idle: body_idle + UPLOAD_IDLE_MARGIN,
            response: body_total + UPLOAD_RESPONSE_MARGIN,
        }
    }
}

pub(super) fn upload_deadlines(repository: &ConfigRepository) -> PluginResult<UploadDeadlines> {
    let body_idle = server_timeout(
        repository,
        "server.http.body_idle_timeout",
        DEFAULT_BODY_IDLE_TIMEOUT,
    )?;
    let body_total = server_timeout(repository, "server.http.body_timeout", DEFAULT_BODY_TIMEOUT)?;
    Ok(UploadDeadlines::from_body_timeouts(body_idle, body_total))
}

fn server_timeout(
    repository: &ConfigRepository,
    path: &str,
    default: Duration,
) -> PluginResult<Duration> {
    if !repository
        .contains(path)
        .map_err(|error| error.to_string())?
    {
        return Ok(default);
    }
    Ok(repository
        .get::<humantime_serde::Serde<Duration>>(path)
        .map_err(|error| error.to_string())?
        .into_inner())
}

/// 浏览器要在发请求之前知道服务端的硬限额，否则只能按硬编码常量截断，
/// 与运维改过的配置不一致时表现为无解释的 400/413，或在服务端仍在执行时判命令超时。
pub(super) fn body(
    limits: &LivecellLimits,
    max_store_bytes: usize,
    uploads: UploadDeadlines,
) -> serde_json::Value {
    serde_json::json!({
        "protocol": PROTOCOL_VERSION,
        "transport": ["get", "query", "post", "websocket"],
        "limits": {
            "operations": limits.max_operations_per_message,
            "request_bytes": limits.max_request_bytes,
            "store_bytes": max_store_bytes,
            "command_timeout_ms": millis(limits.command_timeout),
            "upload_idle_timeout_ms": millis(uploads.idle),
            "upload_response_timeout_ms": millis(uploads.response),
        },
    })
}

fn millis(duration: Duration) -> u64 {
    u64::try_from(duration.as_millis()).unwrap_or(u64::MAX)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_command_timeout_is_published_in_milliseconds() {
        let limits = LivecellLimits {
            command_timeout: Duration::from_millis(1500),
            ..LivecellLimits::default()
        };
        let uploads =
            UploadDeadlines::from_body_timeouts(DEFAULT_BODY_IDLE_TIMEOUT, DEFAULT_BODY_TIMEOUT);
        let published = body(&limits, 4096, uploads);
        assert_eq!(published["limits"]["command_timeout_ms"], 1500);
        assert_eq!(published["limits"]["store_bytes"], 4096);
    }

    #[test]
    fn upload_deadlines_outlast_the_server_body_timeouts() {
        let uploads =
            UploadDeadlines::from_body_timeouts(Duration::from_secs(45), Duration::from_secs(600));
        let published = body(&LivecellLimits::default(), 4096, uploads);
        assert_eq!(published["limits"]["upload_idle_timeout_ms"], 55_000);
        assert_eq!(published["limits"]["upload_response_timeout_ms"], 630_000);
    }
}
