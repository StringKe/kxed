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
    /// 百分号解码结果不是合法 UTF-8。
    InvalidUtf8(String),
}

impl fmt::Display for EncodingError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidBase64(reason) => write!(formatter, "invalid base64 input: {reason}"),
            Self::InvalidHex(reason) => write!(formatter, "invalid hex input: {reason}"),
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

/// 对百分号编码的文本解码为原始字节。
pub fn decode_url_bytes(input: &str) -> Vec<u8> {
    percent_decode_str(input).collect()
}

fn strip_ascii_whitespace(input: &str) -> String {
    input
        .bytes()
        .filter(|byte| !byte.is_ascii_whitespace())
        .map(char::from)
        .collect()
}
