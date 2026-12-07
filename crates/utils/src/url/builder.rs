//! 链式全协议 `UrlBuilder` 实现。

use crate::url::encode::{
    encode_path_segment, normalize_host, normalize_path_str, normalize_scheme, render_url,
    strip_control_chars,
};
use crate::url::parse::{parse_host_port, parse_url};
use crate::url::{default_port_for_scheme, UrlError};

/// 通用全协议 RFC 3986 URL 解析与链式构建器。
/// 支持 `http`/`https`/`ws`/`wss`/`ftp`/`sftp`/`redis`/`postgres`/`mysql`/`file`、相对路径、IPv6 与 `{scheme}`/`{host}` 模板占位符；
/// `Debug` 与 [`Self::to_redacted_string`] 自动将密码脱敏为 `[REDACTED]`。
#[derive(Clone, Default, PartialEq, Eq)]
pub struct UrlBuilder {
    pub(crate) scheme: Option<String>,
    pub(crate) username: Option<String>,
    pub(crate) password: Option<String>,
    pub(crate) host: Option<String>,
    pub(crate) port: Option<u16>,
    pub(crate) path: String,
    pub(crate) query: Vec<(String, String)>,
    pub(crate) hash: Option<String>,
    pub(crate) protocol_relative: bool,
}

impl UrlBuilder {
    /// 创建空白的 `UrlBuilder`。
    pub fn new() -> Self {
        Self::default()
    }

    /// 按 RFC 3986 解析全协议或相对 URL，自动拦截 ASCII 控制字符（防 CRLF 注入）。
    pub fn parse(input: &str) -> Result<Self, UrlError> {
        parse_url(input)
    }

    /// 设置协议名（自动转小写，保留 `{scheme}` 类模板占位符；传空串清空协议）。
    pub fn scheme(mut self, scheme: impl AsRef<str>) -> Self {
        let normalized = normalize_scheme(scheme.as_ref());
        if normalized.is_empty() {
            self.scheme = None;
        } else {
            self.scheme = Some(normalized);
            self.protocol_relative = false;
        }
        self
    }

    /// 返回当前协议名。
    pub fn scheme_str(&self) -> Option<&str> {
        self.scheme.as_deref()
    }

    /// 是否为 `http` 或 `https` 协议。
    pub fn is_http_or_https(&self) -> bool {
        matches!(self.scheme.as_deref(), Some("http" | "https"))
    }

    /// 是否为不含协议的相对 URL（含协议相对 `//host/...` 与相对路径）。
    pub fn is_relative(&self) -> bool {
        self.scheme.is_none()
    }

    /// 设置用户名（自动剔除控制字符；传空串清空用户名）。
    pub fn username(mut self, username: impl Into<String>) -> Self {
        let cleaned = strip_control_chars(&username.into());
        self.username = (!cleaned.is_empty()).then_some(cleaned);
        self
    }

    /// 设置密码（自动剔除控制字符；传空串清空密码）。
    pub fn password(mut self, password: impl Into<String>) -> Self {
        let cleaned = strip_control_chars(&password.into());
        self.password = (!cleaned.is_empty()).then_some(cleaned);
        self
    }

    /// 返回用户名（若已设置）。
    pub fn username_str(&self) -> Option<&str> {
        self.username.as_deref()
    }

    /// 返回密码明文（若已设置）；日志输出请使用 [`Self::to_redacted_string`]。
    pub fn password_str(&self) -> Option<&str> {
        self.password.as_deref()
    }

    /// 清除用户名与密码凭据。
    pub fn clear_credentials(mut self) -> Self {
        self.username = None;
        self.password = None;
        self
    }

    /// 是否包含用户名或密码凭据。
    pub fn has_credentials(&self) -> bool {
        self.username.is_some() || self.password.is_some()
    }

    /// 设置主机（自动小写域名、剥尾点并为裸 IPv6 补齐方括号；传空串清空主机）。
    pub fn host(mut self, host: impl AsRef<str>) -> Self {
        let normalized = normalize_host(host.as_ref());
        self.host = (!normalized.is_empty()).then_some(normalized);
        self
    }

    /// [`Self::host`] 的语义别名，适用于域名场景。
    pub fn domain(self, domain: impl AsRef<str>) -> Self {
        self.host(domain)
    }

    /// 返回归一化后的主机名或 `[ipv6]` 字面量。
    pub fn host_str(&self) -> Option<&str> {
        self.host.as_deref()
    }

    /// 设置显式端口。
    pub fn port(mut self, port: u16) -> Self {
        self.port = Some(port);
        self
    }

    /// 清除显式端口。
    pub fn clear_port(mut self) -> Self {
        self.port = None;
        self
    }

    /// 返回显式设置的端口号。
    pub fn port_number(&self) -> Option<u16> {
        self.port
    }

    /// 返回生效端口：优先显式端口，否则回退当前协议的内置默认端口。
    pub fn effective_port(&self) -> Option<u16> {
        self.port
            .or_else(|| self.scheme.as_deref().and_then(default_port_for_scheme))
    }

    /// 覆盖完整路径（自动剔除控制字符）。
    pub fn path(mut self, path: impl AsRef<str>) -> Self {
        self.path = strip_control_chars(path.as_ref());
        self
    }

    /// 返回当前路径字符串。
    pub fn path_str(&self) -> &str {
        &self.path
    }

    /// 追加单个路径段：自动按 RFC 3986 转义段内 `/` 等特殊字符，并杜绝产生双斜杠 `//`。
    pub fn push_segment(mut self, segment: impl AsRef<str>) -> Self {
        let cleaned = strip_control_chars(segment.as_ref());
        let encoded = encode_path_segment(&cleaned);
        if self.path.is_empty() || !self.path.ends_with('/') {
            self.path.push('/');
        }
        self.path.push_str(&encoded);
        self
    }

    /// 拼接子路径片段，自动规范衔接处的斜杠，杜绝出现双斜杠 `//`。
    pub fn join_path(mut self, extra: impl AsRef<str>) -> Self {
        let cleaned = strip_control_chars(extra.as_ref());
        let trimmed = cleaned.trim_start_matches('/');
        if trimmed.is_empty() {
            if self.path.is_empty() && cleaned.starts_with('/') {
                self.path.push('/');
            }
            return self;
        }
        if self.path.is_empty() || !self.path.ends_with('/') {
            self.path.push('/');
        }
        self.path.push_str(trimmed);
        self
    }

    /// 规范化路径：折叠连续斜杠并按 RFC 3986 消解 `.` 与 `..` 点段。
    pub fn normalize_path(mut self) -> Self {
        self.path = normalize_path_str(&self.path);
        self
    }

    /// 追加一对查询参数（保序支持同名多值）。
    pub fn query(mut self, key: impl Into<String>, value: impl Into<String>) -> Self {
        self.query.push((
            strip_control_chars(&key.into()),
            strip_control_chars(&value.into()),
        ));
        self
    }

    /// 覆盖指定键的查询参数（保留首次出现位置并移除多余同名项；不存在则追加）。
    pub fn set_query(mut self, key: impl AsRef<str>, value: impl Into<String>) -> Self {
        let key_clean = strip_control_chars(key.as_ref());
        let val_clean = strip_control_chars(&value.into());
        let mut replaced = false;
        self.query.retain_mut(|(k, v)| {
            if k == &key_clean {
                if !replaced {
                    *v = val_clean.clone();
                    replaced = true;
                    true
                } else {
                    false
                }
            } else {
                true
            }
        });
        if !replaced {
            self.query.push((key_clean, val_clean));
        }
        self
    }

    /// 移除指定键的所有查询参数。
    pub fn remove_query(mut self, key: &str) -> Self {
        self.query.retain(|(k, _)| k != key);
        self
    }

    /// 返回指定键的第一个查询参数值。
    pub fn query_param(&self, key: &str) -> Option<&str> {
        self.query
            .iter()
            .find(|(k, _)| k == key)
            .map(|(_, v)| v.as_str())
    }

    /// 返回指定键的全部查询参数值（保持顺序）。
    pub fn query_params(&self, key: &str) -> Vec<&str> {
        self.query
            .iter()
            .filter(|(k, _)| k == key)
            .map(|(_, v)| v.as_str())
            .collect()
    }

    /// 清空全部查询参数。
    pub fn clear_query(mut self) -> Self {
        self.query.clear();
        self
    }

    /// 设置锚点（自动剥离可选前导 `#`；传空串清空锚点）。
    pub fn hash(mut self, hash: impl AsRef<str>) -> Self {
        let cleaned = strip_control_chars(hash.as_ref());
        let stripped = cleaned.strip_prefix('#').unwrap_or(&cleaned);
        self.hash = (!stripped.is_empty()).then(|| stripped.to_owned());
        self
    }

    /// [`Self::hash`] 的 RFC 3986 语义别名。
    pub fn fragment(self, fragment: impl AsRef<str>) -> Self {
        self.hash(fragment)
    }

    /// 返回当前锚点文本（不含前导 `#`）。
    pub fn hash_str(&self) -> Option<&str> {
        self.hash.as_deref()
    }

    /// 清空锚点。
    pub fn clear_hash(mut self) -> Self {
        self.hash = None;
        self
    }

    /// 返回规范化 Origin（`{scheme}://{host}` 或 `{scheme}://{host}:{port}`，默认端口省略）。
    pub fn origin(&self) -> Option<String> {
        let scheme = self.scheme.as_deref()?;
        let host = self.host.as_deref()?;
        if host.is_empty() {
            return None;
        }
        let mut out = format!("{scheme}://{host}");
        if let Some(port) = self.effective_port() {
            if default_port_for_scheme(scheme) != Some(port) {
                out.push(':');
                out.push_str(&port.to_string());
            }
        }
        Some(out)
    }

    /// 判断两个 URL 是否同源（`scheme`、`host` 与生效端口完全一致）。
    pub fn is_same_origin_as(&self, other: &Self) -> bool {
        match (self.origin(), other.origin()) {
            (Some(left), Some(right)) => left == right,
            _ => false,
        }
    }

    /// 展开 `{scheme}` 与 `{host}` 模板占位符（支持 `host` 附带 `:port`），返回展开后的新实例。
    pub fn expand_template(&self, scheme: &str, host: &str) -> Self {
        let mut out = self.clone();
        let scheme_norm = normalize_scheme(scheme);
        let host_trimmed = strip_control_chars(host.trim());
        if let Some(current_scheme) = &self.scheme {
            let replaced = current_scheme.replace("{scheme}", &scheme_norm);
            out.scheme = Some(normalize_scheme(&replaced));
        }
        if let Some(current_host) = &self.host {
            let replaced = current_host
                .replace("{host}", &host_trimmed)
                .replace("{scheme}", &scheme_norm);
            if let Ok((parsed_host, parsed_port)) = parse_host_port(&replaced) {
                out.host = Some(parsed_host);
                if parsed_port.is_some() {
                    out.port = parsed_port;
                }
            } else {
                out.host = Some(normalize_host(&replaced));
            }
        }
        if out.path.contains("{scheme}") || out.path.contains("{host}") {
            out.path = out
                .path
                .replace("{scheme}", &scheme_norm)
                .replace("{host}", &host_trimmed);
        }
        out
    }

    /// 构建完整规范 URL 字符串（默认端口自动省略）。
    pub fn build(&self) -> String {
        render_url(self, false)
    }

    /// 构建密码脱敏后的 URL 字符串（密码替换为 `[REDACTED]`，适用于日志与诊断输出）。
    pub fn to_redacted_string(&self) -> String {
        render_url(self, true)
    }
}
