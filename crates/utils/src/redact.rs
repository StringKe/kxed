//! 结构化 JSON 路径脱敏器与有界日志摘要裁剪，保障凭据不外泄。

use crate::text::{mask_url_credentials, truncate_chars_with_ellipsis};
use serde_json::{Map, Value};
use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};

/// 默认脱敏占位文本。
pub const DEFAULT_REDACTED_PLACEHOLDER: &str = "[REDACTED]";

const DEFAULT_SENSITIVE_KEYS: &[&str] = &[
    "password",
    "passwd",
    "secret",
    "token",
    "access_token",
    "refresh_token",
    "id_token",
    "api_key",
    "apikey",
    "authorization",
    "cookie",
    "set_cookie",
    "private_key",
    "client_secret",
    "session_id",
    "dsn",
];

/// JSON 脱敏与摘要裁剪选项。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RedactOptions {
    sensitive_keys: BTreeSet<String>,
    sensitive_paths: Vec<Vec<String>>,
    placeholder: String,
    max_string_chars: usize,
    max_depth: usize,
    max_collection_items: usize,
}

impl Default for RedactOptions {
    fn default() -> Self {
        Self {
            sensitive_keys: DEFAULT_SENSITIVE_KEYS
                .iter()
                .map(|key| (*key).to_owned())
                .collect(),
            sensitive_paths: Vec::new(),
            placeholder: DEFAULT_REDACTED_PLACEHOLDER.to_owned(),
            max_string_chars: 256,
            max_depth: 16,
            max_collection_items: 64,
        }
    }
}

impl RedactOptions {
    /// 替换完整敏感键名集合（按小写归一化比较）。
    pub fn with_sensitive_keys<I, S>(mut self, keys: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.sensitive_keys = keys
            .into_iter()
            .map(|key| normalize_key(&key.into()))
            .collect();
        self
    }

    /// 追加敏感键名（按小写归一化比较）。
    pub fn with_extra_sensitive_keys<I, S>(mut self, keys: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.sensitive_keys
            .extend(keys.into_iter().map(|key| normalize_key(&key.into())));
        self
    }

    /// 配置点分敏感路径列表（支持 `*` 单段通配符，如 `auth.credentials.key` 或 `users.*.token`）。
    pub fn with_sensitive_paths<I, S>(mut self, paths: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.sensitive_paths = paths
            .into_iter()
            .map(|path| {
                path.into()
                    .split('.')
                    .filter(|segment| !segment.is_empty())
                    .map(normalize_key)
                    .collect()
            })
            .filter(|segments: &Vec<String>| !segments.is_empty())
            .collect();
        self
    }

    /// 设置脱敏占位文本。
    pub fn with_placeholder(mut self, placeholder: impl Into<String>) -> Self {
        self.placeholder = placeholder.into();
        self
    }

    /// 设置单个字符串值的最大保留字符数。
    pub fn with_max_string_chars(mut self, max_chars: usize) -> Self {
        self.max_string_chars = max_chars;
        self
    }

    /// 设置 JSON 递归遍历的最大深度，超深结构以占位摘要替代。
    pub fn with_max_depth(mut self, max_depth: usize) -> Self {
        self.max_depth = max_depth;
        self
    }

    /// 设置单个数组或对象最多保留的条目数。
    pub fn with_max_collection_items(mut self, max_items: usize) -> Self {
        self.max_collection_items = max_items;
        self
    }
}

/// 结构化 JSON 脱敏与摘要器。
#[derive(Clone, Debug, Default)]
pub struct JsonRedactor {
    options: RedactOptions,
}

impl JsonRedactor {
    /// 按给定选项构造脱敏器。
    pub fn new(options: RedactOptions) -> Self {
        Self { options }
    }

    /// 对 JSON 值执行递归路径脱敏、URL 凭据清洗以及深度/长度裁剪。
    pub fn redact_value(&self, value: &Value) -> Value {
        let mut path = Vec::new();
        self.walk(value, &mut path, 0)
    }

    /// 先脱敏再渲染为紧凑 JSON，并按 UTF-8 字符边界裁剪为有界日志摘要。
    pub fn summarize_json(&self, value: &Value, max_chars: usize) -> String {
        let sanitized = self.redact_value(value);
        let rendered = sanitized.to_string();
        truncate_chars_with_ellipsis(&rendered, max_chars)
    }

    fn walk(&self, value: &Value, path: &mut Vec<String>, depth: usize) -> Value {
        if self.matches_sensitive_path(path) {
            return Value::String(self.options.placeholder.clone());
        }
        if depth >= self.options.max_depth && matches!(value, Value::Array(_) | Value::Object(_)) {
            return Value::String("[TRUNCATED_DEPTH]".to_owned());
        }
        match value {
            Value::Null | Value::Bool(_) | Value::Number(_) => value.clone(),
            Value::String(text) => {
                let masked = mask_url_credentials(text);
                Value::String(truncate_chars_with_ellipsis(
                    &masked,
                    self.options.max_string_chars,
                ))
            }
            Value::Array(items) => {
                let limit = self.options.max_collection_items;
                let mut out = Vec::with_capacity(items.len().min(limit) + 1);
                for (index, item) in items.iter().take(limit).enumerate() {
                    path.push(index.to_string());
                    out.push(self.walk(item, path, depth + 1));
                    path.pop();
                }
                if items.len() > limit {
                    out.push(Value::String(format!(
                        "...({} more items)",
                        items.len() - limit
                    )));
                }
                Value::Array(out)
            }
            Value::Object(entries) => {
                let limit = self.options.max_collection_items;
                let mut out = Map::new();
                for (key, item) in entries.iter().take(limit) {
                    let normalized = normalize_key(key);
                    path.push(normalized.clone());
                    let next = if self.options.sensitive_keys.contains(&normalized)
                        || self.matches_sensitive_path(path)
                    {
                        Value::String(self.options.placeholder.clone())
                    } else {
                        self.walk(item, path, depth + 1)
                    };
                    path.pop();
                    out.insert(key.clone(), next);
                }
                if entries.len() > limit {
                    out.insert(
                        "_truncated_keys".to_owned(),
                        Value::from(entries.len() - limit),
                    );
                }
                Value::Object(out)
            }
        }
    }

    fn matches_sensitive_path(&self, path: &[String]) -> bool {
        if path.is_empty() {
            return false;
        }
        self.options.sensitive_paths.iter().any(|pattern| {
            pattern.len() == path.len()
                && pattern
                    .iter()
                    .zip(path.iter())
                    .all(|(pat, seg)| pat == "*" || pat == seg)
        })
    }
}

fn normalize_key(key: &str) -> String {
    key.trim().to_ascii_lowercase().replace('-', "_")
}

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
