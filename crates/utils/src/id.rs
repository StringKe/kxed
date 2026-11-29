//! 时间有序唯一标识与规范 JSON 指纹（`id` feature）：UUIDv7、ULID、无偏差短码与 Canonical JSON BLAKE3。

use serde_json::{Map, Value};
use std::collections::BTreeMap;
use std::fmt;

/// URL 安全 64 字符集，适用于无模偏差的短 ID 与 Token 码生成。
pub const DEFAULT_SHORT_ID_ALPHABET: &str =
    "0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz_-";

/// 标识生成或规范化失败错误。
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum IdError {
    /// 操作系统安全随机源不可用。
    RandomUnavailable(String),
    /// 自定义字符集为空、包含非 ASCII 字符或超过 255 字节。
    InvalidAlphabet(String),
}

impl fmt::Display for IdError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::RandomUnavailable(reason) => {
                write!(formatter, "system csprng unavailable: {reason}")
            }
            Self::InvalidAlphabet(reason) => {
                write!(formatter, "invalid short id alphabet: {reason}")
            }
        }
    }
}

impl std::error::Error for IdError {}

/// 生成时间有序的 UUIDv7 标准连字符字符串。
pub fn new_uuid_v7() -> String {
    uuid::Uuid::now_v7().to_string()
}

/// 生成时间有序的 UUIDv7 原始 16 字节。
pub fn new_uuid_v7_bytes() -> [u8; 16] {
    *uuid::Uuid::now_v7().as_bytes()
}

/// 生成时间有序的 Crockford Base32 ULID 字符串（26 字符）。
pub fn new_ulid() -> String {
    ulid::Ulid::generate().to_string()
}

/// 生成指定长度的 URL 安全随机短码（拒绝采样消除模偏差）。
pub fn random_short_id(len: usize) -> Result<String, IdError> {
    random_short_id_with_alphabet(len, DEFAULT_SHORT_ID_ALPHABET)
}

/// 按自定义 ASCII 字符集生成无模偏差的加密安全随机短码。
pub fn random_short_id_with_alphabet(len: usize, alphabet: &str) -> Result<String, IdError> {
    let bytes = alphabet.as_bytes();
    if bytes.is_empty() || bytes.len() > 255 || !alphabet.is_ascii() {
        return Err(IdError::InvalidAlphabet(
            "alphabet must be 1..=255 ASCII characters".to_owned(),
        ));
    }
    if len == 0 {
        return Ok(String::new());
    }
    let alphabet_len = bytes.len();
    let max_unbiased = (256 / alphabet_len) * alphabet_len;
    let mut output = String::with_capacity(len);
    let mut scratch = [0u8; 64];
    while output.len() < len {
        getrandom::fill(&mut scratch)
            .map_err(|error| IdError::RandomUnavailable(error.to_string()))?;
        for &sample in &scratch {
            if usize::from(sample) < max_unbiased {
                output.push(char::from(bytes[usize::from(sample) % alphabet_len]));
                if output.len() == len {
                    break;
                }
            }
        }
    }
    Ok(output)
}

/// 递归按键名 UTF-8 字典序排列对象字段，输出无空白的确定性 Canonical JSON 文本。
pub fn canonical_json_string(value: &Value) -> String {
    canonicalize_value(value).to_string()
}

/// 计算 Canonical JSON 的 64 位小写十六进制 BLAKE3 指纹。
pub fn canonical_json_blake3(value: &Value) -> String {
    let canonical = canonical_json_string(value);
    blake3::hash(canonical.as_bytes()).to_hex().to_string()
}

/// 计算 Canonical JSON 的确定性 64 位无符号整数指纹（取 BLAKE3 摘要前 8 字节小端编码）。
pub fn canonical_json_u64(value: &Value) -> u64 {
    let canonical = canonical_json_string(value);
    let digest = blake3::hash(canonical.as_bytes());
    let bytes = digest.as_bytes();
    u64::from_le_bytes([
        bytes[0], bytes[1], bytes[2], bytes[3], bytes[4], bytes[5], bytes[6], bytes[7],
    ])
}

fn canonicalize_value(value: &Value) -> Value {
    match value {
        Value::Object(entries) => {
            let sorted: BTreeMap<&String, Value> = entries
                .iter()
                .map(|(key, val)| (key, canonicalize_value(val)))
                .collect();
            let mut map = Map::with_capacity(sorted.len());
            for (key, val) in sorted {
                map.insert(key.clone(), val);
            }
            Value::Object(map)
        }
        Value::Array(items) => Value::Array(items.iter().map(canonicalize_value).collect()),
        other => other.clone(),
    }
}
