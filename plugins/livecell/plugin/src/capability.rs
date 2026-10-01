//! `GET /_livecell` 的能力发现体：协议版本、可用传输与浏览器必须遵守的限额。

use kxed_livecell::{LivecellLimits, PROTOCOL_VERSION};

/// 浏览器要在发请求之前知道服务端的硬限额，否则只能按硬编码常量截断，
/// 与运维改过的配置不一致时表现为无解释的 400/413，或在服务端仍在执行时判命令超时。
pub(super) fn body(limits: &LivecellLimits, max_store_bytes: usize) -> serde_json::Value {
    serde_json::json!({
        "protocol": PROTOCOL_VERSION,
        "transport": ["get", "query", "post", "websocket"],
        "limits": {
            "operations": limits.max_operations_per_message,
            "request_bytes": limits.max_request_bytes,
            "store_bytes": max_store_bytes,
            "command_timeout_ms": u64::try_from(limits.command_timeout.as_millis()).unwrap_or(u64::MAX),
        },
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn the_command_timeout_is_published_in_milliseconds() {
        let limits = LivecellLimits {
            command_timeout: Duration::from_millis(1500),
            ..LivecellLimits::default()
        };
        let published = body(&limits, 4096);
        assert_eq!(published["limits"]["command_timeout_ms"], 1500);
        assert_eq!(published["limits"]["store_bytes"], 4096);
    }
}
