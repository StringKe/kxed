//! `GET /_livewire` 的能力发现体：协议版本、可用传输与浏览器必须遵守的限额。

use kxed_livewire::{LivewireLimits, PROTOCOL_VERSION};

/// 浏览器要在发请求之前知道服务端的三条硬限额，否则只能按硬编码常量截断，
/// 与运维改过的配置不一致时表现为无解释的 400/413。
pub(super) fn body(limits: &LivewireLimits, max_store_bytes: usize) -> serde_json::Value {
    serde_json::json!({
        "protocol": PROTOCOL_VERSION,
        "transport": ["get", "query", "post", "websocket"],
        "limits": {
            "operations": limits.max_operations_per_message,
            "request_bytes": limits.max_request_bytes,
            "store_bytes": max_store_bytes,
        },
    })
}
