use super::super::limits::MAX_HTTP_BODY_LIMIT;
use super::{ConfigError, ServerConfig, bounded_count, config_error};
use kxed_core::ConfigSection;

/// 4MiB 与 gRPC 生态的默认单消息上限一致。
pub(super) const DEFAULT_GRPC_MAX_MESSAGE_BYTES: usize = 4 * 1024 * 1024;

#[derive(serde::Deserialize)]
pub(super) struct GrpcSection {
    streaming: bool,
    max_message_bytes: usize,
}

/// `content-type: application/grpc*` 请求的处置：请求体上限换成 `max_message_bytes`；
/// `streaming` 打开时这类请求不受 `http.handler_timeout` 与 `http.body_timeout` 截断，只受空闲期限约束。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct GrpcLimits {
    pub(crate) streaming: bool,
    pub(crate) max_message_bytes: usize,
}

impl Default for GrpcLimits {
    fn default() -> Self {
        Self {
            streaming: false,
            max_message_bytes: DEFAULT_GRPC_MAX_MESSAGE_BYTES,
        }
    }
}

pub(super) fn defaults() -> serde_json::Value {
    serde_json::json!({
        "streaming": false,
        "max_message_bytes": DEFAULT_GRPC_MAX_MESSAGE_BYTES
    })
}

impl GrpcSection {
    /// 流式 gRPC 依赖 HTTP/2 的多路复用与 trailers，`h2_enabled` 为假时 fail-closed。
    pub(super) fn limits(&self, h2_enabled: bool) -> Result<GrpcLimits, ConfigError> {
        if self.streaming && !h2_enabled {
            return Err(config_error(
                ServerConfig::NAMESPACE,
                "http.grpc.streaming requires http.h2.enabled = true",
            ));
        }
        Ok(GrpcLimits {
            streaming: self.streaming,
            max_message_bytes: bounded_count(
                "http.grpc.max_message_bytes",
                self.max_message_bytes,
                MAX_HTTP_BODY_LIMIT,
            )?,
        })
    }
}

/// 按 `content-type` 认出 gRPC 请求：`application/grpc`、`application/grpc+proto` 等。
pub(crate) fn is_grpc(headers: &kxed_core::http::HeaderMap) -> bool {
    headers
        .get(kxed_core::http::header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .is_some_and(|value| {
            value
                .get(..16)
                .is_some_and(|prefix| prefix.eq_ignore_ascii_case("application/grpc"))
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use kxed_core::http::{HeaderMap, HeaderValue, header};

    #[test]
    fn grpc_requests_are_recognised_by_content_type() {
        let mut headers = HeaderMap::new();
        assert!(!is_grpc(&headers));
        for (value, grpc) in [
            ("application/grpc", true),
            ("application/grpc+proto", true),
            ("Application/GRPC-web", true),
            ("application/json", false),
            ("application/gr", false),
        ] {
            headers.insert(header::CONTENT_TYPE, HeaderValue::from_static(value));
            assert_eq!(is_grpc(&headers), grpc, "{value}");
        }
    }
}
