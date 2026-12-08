//! 通用编解码模块：Base64 / Base64Url、Hex、URL 百分号编解码，以及 `compression` 特性下的有界流式解压与压缩。

#[cfg(feature = "compression")]
#[cfg_attr(docsrs, doc(cfg(feature = "compression")))]
mod compression;

#[cfg(feature = "compression")]
#[cfg_attr(docsrs, doc(cfg(feature = "compression")))]
pub use compression::{
    deflate_compress, gunzip_bounded, gunzip_reader_bounded, gzip_compress, inflate_bounded,
    inflate_reader_bounded, zstd_compress, zstd_decompress_bounded, zstd_decompress_reader_bounded,
    DecompressError, DEFAULT_MAX_DECOMPRESSED_BYTES,
};

use base64::engine::general_purpose::{STANDARD, STANDARD_NO_PAD, URL_SAFE, URL_SAFE_NO_PAD};
use base64::Engine;
use percent_encoding::{percent_decode_str, utf8_percent_encode, AsciiSet, NON_ALPHANUMERIC};
use std::borrow::Cow;
use std::fmt;

/// RFC 3986 非保留字符以外全部进行百分号编码。
const URL_COMPONENT_SET: &AsciiSet = &NON_ALPHANUMERIC
    .remove(b'-')
    .remove(b'_')
    .remove(b'.')
    .remove(b'~');

/// 文本编码解码失败错误。
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum EncodingError {
    /// Base64 或 Base64Url 文本格式非法。
    InvalidBase64(String),
    /// 十六进制字符串长度非法或含无效字符。
    InvalidHex(String),
    /// 百分号编码序列不完整或包含非法十六进制字符。
    InvalidPercentEncoding(String),
    /// 百分号解码结果不是合法 UTF-8。
    InvalidUtf8(String),
}

impl fmt::Display for EncodingError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidBase64(reason) => write!(formatter, "invalid base64 input: {reason}"),
            Self::InvalidHex(reason) => write!(formatter, "invalid hex input: {reason}"),
            Self::InvalidPercentEncoding(reason) => {
                write!(formatter, "invalid percent-encoding: {reason}")
            }
            Self::InvalidUtf8(reason) => {
                write!(formatter, "decoded bytes are not valid utf-8: {reason}")
            }
        }
    }
}

impl std::error::Error for EncodingError {}

/// 标准 Base64 编码（带 `=` 填充）。
pub fn encode_base64(input: &[u8]) -> String {
    STANDARD.encode(input)
}

/// URL 安全 Base64Url 编码（无 `=` 填充）。
pub fn encode_base64_url(input: &[u8]) -> String {
    URL_SAFE_NO_PAD.encode(input)
}

/// URL 安全 Base64Url 编码（带 `=` 填充）。
pub fn encode_base64_url_padded(input: &[u8]) -> String {
    URL_SAFE.encode(input)
}

/// 解码标准 Base64，自动忽略 ASCII 空白并兼容无填充写法。
pub fn decode_base64(input: &str) -> Result<Vec<u8>, EncodingError> {
    let cleaned = strip_ascii_whitespace(input);
    let trimmed = cleaned.trim_end_matches('=');
    STANDARD_NO_PAD
        .decode(trimmed)
        .map_err(|error| EncodingError::InvalidBase64(error.to_string()))
}

/// 解码 Base64Url，自动忽略 ASCII 空白并兼容带填充与无填充写法。
pub fn decode_base64_url(input: &str) -> Result<Vec<u8>, EncodingError> {
    let cleaned = strip_ascii_whitespace(input);
    let trimmed = cleaned.trim_end_matches('=');
    URL_SAFE_NO_PAD
        .decode(trimmed)
        .map_err(|error| EncodingError::InvalidBase64(error.to_string()))
}

/// 宽松解码标准 Base64 或 Base64Url（忽略 ASCII 空白与填充差异）。
pub fn decode_base64_flexible(input: &str) -> Result<Vec<u8>, EncodingError> {
    let cleaned = strip_ascii_whitespace(input);
    let trimmed = cleaned.trim_end_matches('=');
    if trimmed.contains('-') || trimmed.contains('_') {
        URL_SAFE_NO_PAD
            .decode(trimmed)
            .map_err(|error| EncodingError::InvalidBase64(error.to_string()))
    } else {
        STANDARD_NO_PAD
            .decode(trimmed)
            .map_err(|error| EncodingError::InvalidBase64(error.to_string()))
    }
}

/// 编码为小写十六进制字符串。
pub fn encode_hex(input: &[u8]) -> String {
    const_hex::encode(input)
}

/// 编码为大写十六进制字符串。
pub fn encode_hex_upper(input: &[u8]) -> String {
    const_hex::encode_upper(input)
}

/// 解码十六进制字符串，忽略首尾空白且不区分大小写。
pub fn decode_hex(input: &str) -> Result<Vec<u8>, EncodingError> {
    const_hex::decode(input.trim()).map_err(|error| EncodingError::InvalidHex(error.to_string()))
}

/// 按 RFC 3986 对 URL 片段进行百分号编码。
pub fn encode_url_component(input: &str) -> String {
    utf8_percent_encode(input, URL_COMPONENT_SET).to_string()
}

/// 对百分号编码的 URL 片段解码为 UTF-8 字符串。
pub fn decode_url_component(input: &str) -> Result<String, EncodingError> {
    percent_decode_str(input)
        .decode_utf8()
        .map(|decoded| decoded.into_owned())
        .map_err(|error| EncodingError::InvalidUtf8(error.to_string()))
}

/// 判断文本中的所有百分号转义序列均完整且由合法十六进制字符构成。
pub fn is_well_formed_percent_encoded(input: &str) -> bool {
    let bytes = input.as_bytes();
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%' {
            if index + 2 >= bytes.len()
                || !bytes[index + 1].is_ascii_hexdigit()
                || !bytes[index + 2].is_ascii_hexdigit()
            {
                return false;
            }
            index += 3;
        } else {
            index += 1;
        }
    }
    true
}

/// 严格解码百分号编码的 URL 片段：拒绝孤立 `%`、不完整转义、非法十六进制及非 UTF-8 字节。
pub fn decode_url_component_strict(input: &str) -> Result<String, EncodingError> {
    if !is_well_formed_percent_encoded(input) {
        return Err(EncodingError::InvalidPercentEncoding(
            "malformed percent escape sequence".to_owned(),
        ));
    }
    decode_url_component(input)
}

/// 按 `application/x-www-form-urlencoded` 规则解码单个表单字段（`+` 视为空格，严格校验 `%XX`）。
pub fn decode_form_component(raw: &str) -> Result<String, EncodingError> {
    if !raw.contains('+') {
        return decode_url_component_strict(raw);
    }
    let replaced = raw.replace('+', " ");
    decode_url_component_strict(&replaced)
}

/// 解析 `application/x-www-form-urlencoded` 请求体或查询串，返回保序键值对列表。
pub fn parse_form_urlencoded(raw: &str) -> Result<Vec<(String, String)>, EncodingError> {
    let mut pairs = Vec::new();
    for pair in raw.split('&') {
        if pair.is_empty() {
            continue;
        }
        let (key, value) = match pair.split_once('=') {
            Some((k, v)) => (k, v),
            None => (pair, ""),
        };
        pairs.push((decode_form_component(key)?, decode_form_component(value)?));
    }
    Ok(pairs)
}

/// 对百分号编码的文本解码为原始字节。
pub fn decode_url_bytes(input: &str) -> Vec<u8> {
    percent_decode_str(input).collect()
}

/// 常量时间字节切片比对：先校验长度一致，再逐字节 XOR 累加并通过 `black_box` 阻止编译器短路优化。
pub fn is_constant_time_eq(left: &[u8], right: &[u8]) -> bool {
    if left.len() != right.len() {
        return false;
    }
    let mut diff = 0u8;
    for (&lhs, &rhs) in left.iter().zip(right.iter()) {
        diff |= lhs ^ rhs;
    }
    std::hint::black_box(diff) == 0
}

fn strip_ascii_whitespace(input: &str) -> Cow<'_, str> {
    if !input.bytes().any(|byte| byte.is_ascii_whitespace()) {
        return Cow::Borrowed(input);
    }
    let mut cleaned = String::with_capacity(input.len());
    for ch in input.chars() {
        if !ch.is_ascii_whitespace() {
            cleaned.push(ch);
        }
    }
    Cow::Owned(cleaned)
}
