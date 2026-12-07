//! 全协议 RFC 3986 URL 解析、规范化与链式构建工具（零额外依赖、零 `unsafe`）。

mod builder;
mod encode;
mod parse;
#[cfg(test)]
mod tests;

pub use builder::UrlBuilder;

use crate::url::encode::REDACTED_PASSWORD;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::fmt;
use std::str::FromStr;

/// URL 解析与规范化失败错误。
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum UrlError {
    /// 输入为空或仅包含空白。
    EmptyInput,
    /// 输入包含 ASCII 控制字符（如 `\r`、`\n`、`\0`），拒绝以防响应头或协议注入。
    ControlChar,
    /// 协议名（scheme）不符合 RFC 3986 语法或模板占位符规范。
    InvalidScheme(String),
    /// 主机名、IPv4/IPv6 地址或主机模板占位符非法。
    InvalidHost(String),
    /// 端口号不是合法的 16 位无符号整数。
    InvalidPort(String),
    /// 百分号编码序列不完整、含非法十六进制或解码结果不是合法 UTF-8。
    InvalidEncoding(String),
    /// 需要 authority 主机的协议（非 `file`）缺少主机部分。
    MissingHost,
}

impl fmt::Display for UrlError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::EmptyInput => f.write_str("url input is empty"),
            Self::ControlChar => f.write_str("url contains forbidden ascii control character"),
            Self::InvalidScheme(scheme) => write!(f, "invalid url scheme: {scheme}"),
            Self::InvalidHost(host) => write!(f, "invalid url host: {host}"),
            Self::InvalidPort(port) => write!(f, "invalid url port: {port}"),
            Self::InvalidEncoding(reason) => write!(f, "invalid percent-encoding: {reason}"),
            Self::MissingHost => f.write_str("url authority is missing host"),
        }
    }
}

impl std::error::Error for UrlError {}

/// 返回常见网络与应用协议的默认端口（不区分大小写）。
pub fn default_port_for_scheme(scheme: &str) -> Option<u16> {
    if scheme.eq_ignore_ascii_case("http") || scheme.eq_ignore_ascii_case("ws") {
        Some(80)
    } else if scheme.eq_ignore_ascii_case("https") || scheme.eq_ignore_ascii_case("wss") {
        Some(443)
    } else if scheme.eq_ignore_ascii_case("ftp") {
        Some(21)
    } else if scheme.eq_ignore_ascii_case("ftps") {
        Some(990)
    } else if scheme.eq_ignore_ascii_case("sftp") || scheme.eq_ignore_ascii_case("ssh") {
        Some(22)
    } else if scheme.eq_ignore_ascii_case("redis") || scheme.eq_ignore_ascii_case("rediss") {
        Some(6379)
    } else if scheme.eq_ignore_ascii_case("postgres") || scheme.eq_ignore_ascii_case("postgresql") {
        Some(5432)
    } else if scheme.eq_ignore_ascii_case("mysql") {
        Some(3306)
    } else {
        None
    }
}

impl fmt::Display for UrlBuilder {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.build())
    }
}

impl fmt::Debug for UrlBuilder {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let redacted_password = self.password.as_ref().map(|_| REDACTED_PASSWORD);
        f.debug_struct("UrlBuilder")
            .field("scheme", &self.scheme)
            .field("username", &self.username)
            .field("password", &redacted_password)
            .field("host", &self.host)
            .field("port", &self.port)
            .field("path", &self.path)
            .field("query", &self.query)
            .field("hash", &self.hash)
            .finish()
    }
}

impl FromStr for UrlBuilder {
    type Err = UrlError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Self::parse(s)
    }
}

impl Serialize for UrlBuilder {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        serializer.serialize_str(&self.build())
    }
}

impl<'de> Deserialize<'de> for UrlBuilder {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let raw = String::deserialize(deserializer)?;
        Self::parse(&raw).map_err(serde::de::Error::custom)
    }
}
