//! 统一脱敏管线：所有进入调试 trace 内存的数据必须先经此处清洗，防止 Cookie、Token、SQL 敏感值留存内存。

use serde_json::Value;
use std::collections::BTreeMap;

pub const REDACTED: &str = "[REDACTED]";
const MAX_TEXT_BYTES: usize = 2048;

const SENSITIVE_KEY_PATTERNS: &[&str] = &[
    "password",
    "passwd",
    "pwd",
    "secret",
    "token",
    "api_key",
    "apikey",
    "access_key",
    "private_key",
    "authorization",
    "cookie",
    "set-cookie",
    "set_cookie",
    "x-origin-secret",
    "x-csrf-token",
    "csrf",
    "totp",
    "otp",
    "hash",
    "salt",
    "credential",
    "session_id",
    "sessionid",
    "jwt",
    "bearer",
    "signature",
    "cvv",
    "card_number",
    "credit_card",
    "ssn",
];

/// 判断字段名、Header 名或参数名是否属于敏感信息。
pub fn is_sensitive_key(key: &str) -> bool {
    let lower = key.to_ascii_lowercase();
    SENSITIVE_KEY_PATTERNS
        .iter()
        .any(|pattern| lower.contains(pattern))
}

/// 截断过长字符串，保持 UTF-8 字符边界。
pub fn truncate_text(input: &str, max_bytes: usize) -> String {
    if input.len() <= max_bytes {
        return input.to_owned();
    }
    let mut end = max_bytes;
    while end > 0 && !input.is_char_boundary(end) {
        end -= 1;
    }
    let mut out = String::with_capacity(end + 3);
    out.push_str(&input[..end]);
    out.push_str("...");
    out
}

/// 脱敏单个值：敏感键名或 Bearer/JWT 形态一律替换为 `[REDACTED]`，其余递归清洗并截断。
pub fn redact_field_value(key: &str, value: Value) -> Value {
    if is_sensitive_key(key) {
        return Value::String(REDACTED.to_owned());
    }
    redact_value_inner(value)
}

fn redact_value_inner(value: Value) -> Value {
    match value {
        Value::String(text) => {
            if looks_like_secret_value(&text) {
                Value::String(REDACTED.to_owned())
            } else {
                Value::String(truncate_text(&text, MAX_TEXT_BYTES))
            }
        }
        Value::Array(items) => Value::Array(items.into_iter().map(redact_value_inner).collect()),
        Value::Object(map) => Value::Object(
            map.into_iter()
                .map(|(k, v)| {
                    let clean = redact_field_value(&k, v);
                    (k, clean)
                })
                .collect(),
        ),
        other => other,
    }
}

/// 清洗字段表中的所有键值。
pub fn redact_fields(fields: BTreeMap<String, Value>) -> BTreeMap<String, Value> {
    fields
        .into_iter()
        .map(|(k, v)| {
            let clean = redact_field_value(&k, v);
            (k, clean)
        })
        .collect()
}

fn looks_like_secret_value(text: &str) -> bool {
    let trimmed = text.trim();
    let lower = trimmed.to_ascii_lowercase();
    if lower.starts_with("bearer ") || lower.starts_with("basic ") {
        return true;
    }
    // 三段式 JWT（eyJ...）直接脱敏。
    trimmed.starts_with("eyJ") && trimmed.matches('.').count() == 2 && trimmed.len() >= 32
}

/// 将 SQL 中的字符串字面量、数值与十六进制常量归一化为 `?`，用于安全展示与 N+1 去重聚合。
pub fn redact_sql_template(sql: &str) -> String {
    let bytes = sql.as_bytes();
    let mut out = String::with_capacity(sql.len().min(MAX_TEXT_BYTES));
    let mut i = 0;
    let mut last_space = false;

    while i < bytes.len() && out.len() < MAX_TEXT_BYTES {
        let ch = bytes[i];
        if ch == b'\'' {
            out.push('?');
            last_space = false;
            i += 1;
            while i < bytes.len() {
                if bytes[i] == b'\'' {
                    i += 1;
                    if i < bytes.len() && bytes[i] == b'\'' {
                        i += 1;
                        continue;
                    }
                    break;
                }
                if bytes[i] == b'\\' && i + 1 < bytes.len() {
                    i += 2;
                    continue;
                }
                i += 1;
            }
            continue;
        }
        if ch == b'0' && i + 1 < bytes.len() && matches!(bytes[i + 1], b'x' | b'X') {
            let prev_ok = i == 0 || !is_ident_byte(bytes[i - 1]);
            if prev_ok {
                out.push('?');
                last_space = false;
                i += 2;
                while i < bytes.len() && bytes[i].is_ascii_hexdigit() {
                    i += 1;
                }
                continue;
            }
        }
        if ch.is_ascii_digit() && (i == 0 || !is_ident_byte(bytes[i - 1])) {
            out.push('?');
            last_space = false;
            while i < bytes.len() && (bytes[i].is_ascii_digit() || bytes[i] == b'.') {
                i += 1;
            }
            continue;
        }
        if ch.is_ascii_whitespace() {
            if !last_space && !out.is_empty() {
                out.push(' ');
                last_space = true;
            }
            i += 1;
            continue;
        }
        let rest = &sql[i..];
        let Some(c) = rest.chars().next() else {
            break;
        };
        out.push(c);
        last_space = false;
        i += c.len_utf8();
    }
    if out.ends_with(' ') {
        out.pop();
    }
    if i < bytes.len() {
        out.push_str("...");
    }
    out
}

fn is_ident_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'$'
}

/// 粗估 `serde_json::Value` 内存占用，避免复杂嵌套字段低估单条 trace 字节上限。
pub(super) fn estimate_json_bytes(value: &Value, depth: usize) -> usize {
    if depth >= 6 {
        return 16;
    }
    match value {
        Value::Null | Value::Bool(_) => 8,
        Value::Number(_) => 16,
        Value::String(s) => s.len() + 24,
        Value::Array(items) => items
            .iter()
            .fold(24_usize, |acc, v| acc.saturating_add(estimate_json_bytes(v, depth + 1))),
        Value::Object(map) => map.iter().fold(32_usize, |acc, (k, v)| {
            acc.saturating_add(k.len() + 16)
                .saturating_add(estimate_json_bytes(v, depth + 1))
        }),
    }
}

/// 脱敏 dev 模式下可选记录的 SQL 绑定参数。
pub fn redact_sql_param(column_hint: Option<&str>, raw: &str) -> String {
    if column_hint.is_some_and(is_sensitive_key) || looks_like_secret_value(raw) {
        return REDACTED.to_owned();
    }
    truncate_text(raw, 128)
}

/// 脱敏 URL：去除 userinfo 凭据并对敏感 query 参数值替换 `[REDACTED]`（同时兼容相对路径）。
pub fn redact_url(raw: &str) -> String {
    let (mut parsed, is_relative) = match url::Url::parse(raw) {
        Ok(url) => (url, false),
        Err(_) if raw.starts_with('/') && !raw.starts_with("//") => {
            match url::Url::parse(&format!("http://kxed.invalid{raw}")) {
                Ok(url) => (url, true),
                Err(_) => return truncate_text(raw, 512),
            }
        }
        Err(_) => return truncate_text(raw, 512),
    };
    if !parsed.username().is_empty() || parsed.password().is_some() {
        let _ = parsed.set_username(REDACTED);
        let _ = parsed.set_password(None);
    }
    if parsed.query().is_some() {
        let pairs: Vec<(String, String)> = parsed
            .query_pairs()
            .map(|(k, v)| {
                let clean = if is_sensitive_key(&k) || looks_like_secret_value(&v) {
                    REDACTED.to_owned()
                } else {
                    truncate_text(&v, 128)
                };
                (k.into_owned(), clean)
            })
            .collect();
        parsed.query_pairs_mut().clear().extend_pairs(pairs);
    }
    if is_relative {
        let mut out = parsed.path().to_owned();
        if let Some(q) = parsed.query() {
            out.push('?');
            out.push_str(q);
        }
        return truncate_text(&out, 1024);
    }
    truncate_text(parsed.as_str(), 1024)
}

/// 解析入站 `Cookie` 请求头：只返回 Cookie 名称与值字节长度，绝不保留明文值。
pub fn redact_cookie_header(header: &str) -> Vec<(String, usize)> {
    header
        .split(';')
        .filter_map(|pair| {
            let trimmed = pair.trim();
            if trimmed.is_empty() {
                return None;
            }
            let (name, value) = trimmed.split_once('=').unwrap_or((trimmed, ""));
            let name = name.trim();
            (!name.is_empty()).then(|| (name.to_owned(), value.trim().len()))
        })
        .collect()
}

/// 脱敏出站 `Set-Cookie` 响应头：保留 Cookie 名称与安全属性，将值恒替换为 `[REDACTED]`。
pub fn redact_set_cookie_header(header: &str) -> String {
    let mut parts = header.split(';');
    let Some(first) = parts.next() else {
        return String::new();
    };
    let name = first
        .split_once('=')
        .map_or(first.trim(), |(name, _)| name.trim());
    let mut out = format!("{name}={REDACTED}");
    for attr in parts {
        let attr = attr.trim();
        if !attr.is_empty() {
            out.push_str("; ");
            out.push_str(attr);
        }
    }
    truncate_text(&out, 512)
}
