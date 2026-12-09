//! HTTP 请求头/响应头凭据脱敏工具，保障敏感头与内嵌 URL 凭据不外泄。

use crate::text::mask_url_credentials;
use std::borrow::Cow;
use std::collections::BTreeMap;

/// 默认脱敏占位文本。
pub const DEFAULT_REDACTED_PLACEHOLDER: &str = "[REDACTED]";

/// 判定 HTTP 请求头/响应头名是否承载认证凭据或密钥。
pub fn is_sensitive_header(name: &str) -> bool {
    let lower = name.trim().to_ascii_lowercase();
    matches!(
        lower.as_str(),
        "authorization"
            | "proxy-authorization"
            | "cookie"
            | "set-cookie"
            | "x-api-key"
            | "api-key"
            | "apikey"
            | "x-auth-token"
    ) || lower.contains("secret")
        || lower.contains("token")
        || lower.contains("password")
        || lower.contains("passwd")
        || lower.contains("credential")
        || lower.contains("api-key")
        || lower.contains("apikey")
        || lower.contains("auth")
}

/// 按头名对单个 HTTP 头值执行脱敏：敏感头直接替换为 `[REDACTED]`，其余头清洗内嵌 URL 凭据。
pub fn mask_header_value<'a>(name: &str, value: &'a str) -> Cow<'a, str> {
    if is_sensitive_header(name) {
        return Cow::Borrowed(DEFAULT_REDACTED_PLACEHOLDER);
    }
    let masked = mask_url_credentials(value);
    if masked == value {
        Cow::Borrowed(value)
    } else {
        Cow::Owned(masked)
    }
}

/// 批量脱敏键值表形式的 HTTP 头：头名归一化为小写，敏感头替换为 `[REDACTED]`，其余清洗 URL 凭据。
pub fn mask_header_map(headers: &BTreeMap<String, String>) -> BTreeMap<String, String> {
    headers
        .iter()
        .map(|(name, value)| {
            let lower = name.trim().to_ascii_lowercase();
            let rendered = mask_header_value(&lower, value).into_owned();
            (lower, rendered)
        })
        .collect()
}

#[cfg(test)]
mod header_tests {
    use super::{is_sensitive_header, mask_header_value, DEFAULT_REDACTED_PLACEHOLDER};
    use std::borrow::Cow;

    #[test]
    fn sensitive_header_detection_matches_common_auth_and_secret_names() {
        for name in [
            "Authorization",
            "proxy-authorization",
            "Cookie",
            "Set-Cookie",
            "X-Api-Key",
            "X-Auth-Token",
            "X-Webhook-Secret",
            "X-Client-Password",
            "X-Custom-Credential",
        ] {
            assert!(is_sensitive_header(name), "{name} should be sensitive");
            assert_eq!(
                mask_header_value(name, "plain-secret"),
                Cow::Borrowed(DEFAULT_REDACTED_PLACEHOLDER)
            );
        }
        assert!(!is_sensitive_header("X-Trace-Id"));
        assert!(!is_sensitive_header("Content-Type"));
    }

    #[test]
    fn mask_header_value_preserves_plain_and_scrubs_url_credentials() {
        assert_eq!(
            mask_header_value("X-Trace-Id", "trace_123"),
            Cow::Borrowed("trace_123")
        );
        let masked = mask_header_value("Referer", "https://alice:topsecret@hooks.example.com/cb");
        assert!(!masked.contains("topsecret"));
        assert!(masked.contains("hooks.example.com/cb"));
    }
}
