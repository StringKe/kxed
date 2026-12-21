//! 可轮换的 HMAC-SHA256 盲索引密钥环：支持从 [`AppKeyRing`] 派生或独立主/旧密钥构造，
//! 对所有输入字段执行长度前缀编码，消除分隔符注入与边界拼接冲突。

use super::{AppKey, AppKeyRing};
use kxed_utils::crypto::{hmac_sha256_hex, is_constant_time_eq};
use secrecy::zeroize::Zeroizing;
use std::fmt;
use std::sync::Arc;

/// 盲索引派生密钥的字节长度（256 位）。
pub const BLIND_INDEX_KEY_BYTES: usize = 32;
/// 独立构造盲索引密钥环时每把密钥允许的最少字节数。
pub const MIN_BLIND_INDEX_KEY_BYTES: usize = 32;
/// HMAC-SHA256 盲索引十六进制输出固定长度（64 个小写十六进制字符）。
pub const BLIND_INDEX_HEX_LEN: usize = 64;

const DERIVATION_DOMAIN_PREFIX: &str = "kxed.blind_index.v1.";

/// 构造 [`BlindIndexKeyRing`] 时的参数错误。
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum BlindIndexKeyError {
    /// 派生用途字符串为空或仅含空白。
    #[error("blind index derivation purpose must not be empty")]
    EmptyPurpose,
    /// 独立密钥长度低于安全下限。
    #[error("blind index key must be at least {min} bytes, got {actual}")]
    KeyTooShort { min: usize, actual: usize },
}

/// 可轮换的 HMAC-SHA256 盲索引密钥环：第一把为当前主密钥（用于写入），全部密钥用于检索与比对。
#[derive(Clone)]
pub struct BlindIndexKeyRing {
    keys: Arc<[Zeroizing<Vec<u8>>]>,
}

impl BlindIndexKeyRing {
    /// 从 [`AppKeyRing`] 按 `purpose` 派生盲索引密钥环，自动继承 `app.key` 与 `app.previous_keys` 顺序。
    pub fn derive_from_app_keyring(
        keyring: &AppKeyRing,
        purpose: &str,
    ) -> Result<Self, BlindIndexKeyError> {
        let label = derivation_label(purpose)?;
        let keys: Vec<Zeroizing<Vec<u8>>> = keyring
            .all()
            .iter()
            .map(|app_key| derive_single_key(app_key, &label))
            .collect();
        Ok(Self { keys: keys.into() })
    }

    /// 从单把 [`AppKey`] 按 `purpose` 派生盲索引密钥环。
    pub fn derive_from_app_key(key: &AppKey, purpose: &str) -> Result<Self, BlindIndexKeyError> {
        let label = derivation_label(purpose)?;
        let derived = derive_single_key(key, &label);
        Ok(Self {
            keys: vec![derived].into(),
        })
    }

    /// 使用独立主密钥与可选轮换旧密钥构造盲索引密钥环（每把密钥至少 32 字节）。
    pub fn from_keys<K, I>(current: &[u8], previous: I) -> Result<Self, BlindIndexKeyError>
    where
        K: AsRef<[u8]>,
        I: IntoIterator<Item = K>,
    {
        let mut keys = Vec::new();
        keys.push(checked_raw_key(current)?);
        for key in previous {
            keys.push(checked_raw_key(key.as_ref())?);
        }
        Ok(Self { keys: keys.into() })
    }

    /// 追加一把只用于历史检索/校验的轮换前旧密钥并返回新的密钥环。
    pub fn with_previous_key(&self, previous: &[u8]) -> Result<Self, BlindIndexKeyError> {
        let extra = checked_raw_key(previous)?;
        let mut keys = self.keys.to_vec();
        keys.push(extra);
        Ok(Self { keys: keys.into() })
    }

    /// 密钥环包含的密钥总数（至少为 1）。
    pub fn len(&self) -> usize {
        self.keys.len()
    }

    /// 是否为空（有效构造的密钥环始终非空）。
    pub fn is_empty(&self) -> bool {
        self.keys.is_empty()
    }

    /// 使用当前主密钥计算 `(domain, value)` 的 64 字符小写十六进制盲索引（长度前缀编码，杜绝分隔符冲突）。
    pub fn compute(&self, domain: &str, value: &str) -> String {
        self.compute_parts(&[domain.as_bytes(), value.as_bytes()])
    }

    /// 使用当前主密钥计算多段输入的 64 字符小写十六进制盲索引（每段附带长度前缀，严格无歧义）。
    pub fn compute_parts<P: AsRef<[u8]>>(&self, parts: &[P]) -> String {
        let encoded = encode_framed_parts(parts);
        hmac_sha256_hex(self.keys[0].as_slice(), &encoded)
    }

    /// 返回当前主密钥与全部轮换旧密钥对应的候选盲索引列表（保序去重），供数据库 `IN (...)` 检索。
    pub fn candidates(&self, domain: &str, value: &str) -> Vec<String> {
        self.candidates_parts(&[domain.as_bytes(), value.as_bytes()])
    }

    /// 返回多段输入在主密钥与全部旧密钥下的候选盲索引列表（保序去重）。
    pub fn candidates_parts<P: AsRef<[u8]>>(&self, parts: &[P]) -> Vec<String> {
        let encoded = encode_framed_parts(parts);
        let mut digests = Vec::with_capacity(self.keys.len());
        for key in self.keys.iter() {
            let digest = hmac_sha256_hex(key.as_slice(), &encoded);
            if !digests.contains(&digest) {
                digests.push(digest);
            }
        }
        digests
    }

    /// 以常量时间判断 `digest_hex` 是否匹配 `(domain, value)` 在当前或任一旧密钥下的盲索引。
    pub fn matches(&self, domain: &str, value: &str, digest_hex: &str) -> bool {
        self.matches_parts(&[domain.as_bytes(), value.as_bytes()], digest_hex)
    }

    /// 以常量时间判断 `digest_hex` 是否匹配多段输入在当前或任一旧密钥下的盲索引。
    pub fn matches_parts<P: AsRef<[u8]>>(&self, parts: &[P], digest_hex: &str) -> bool {
        if digest_hex.len() != BLIND_INDEX_HEX_LEN {
            return false;
        }
        let encoded = encode_framed_parts(parts);
        let expected = digest_hex.as_bytes();
        let mut matched = false;
        for key in self.keys.iter() {
            let computed = hmac_sha256_hex(key.as_slice(), &encoded);
            matched |= is_constant_time_eq(computed.as_bytes(), expected);
        }
        matched
    }
}

impl fmt::Debug for BlindIndexKeyRing {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("BlindIndexKeyRing")
            .field("key_count", &self.keys.len())
            .finish()
    }
}

fn derivation_label(purpose: &str) -> Result<String, BlindIndexKeyError> {
    let trimmed = purpose.trim();
    if trimmed.is_empty() {
        return Err(BlindIndexKeyError::EmptyPurpose);
    }
    Ok(format!("{DERIVATION_DOMAIN_PREFIX}{trimmed}"))
}

fn derive_single_key(app_key: &AppKey, label: &str) -> Zeroizing<Vec<u8>> {
    let mut out = Zeroizing::new(vec![0u8; BLIND_INDEX_KEY_BYTES]);
    app_key.derive(label, out.as_mut_slice());
    out
}

fn checked_raw_key(raw: &[u8]) -> Result<Zeroizing<Vec<u8>>, BlindIndexKeyError> {
    if raw.len() < MIN_BLIND_INDEX_KEY_BYTES {
        return Err(BlindIndexKeyError::KeyTooShort {
            min: MIN_BLIND_INDEX_KEY_BYTES,
            actual: raw.len(),
        });
    }
    Ok(Zeroizing::new(raw.to_vec()))
}

/// 长度前缀编码：`[part_count: u64 LE] || ([part.len: u64 LE] || part)*`，彻底杜绝分隔符碰撞。
fn encode_framed_parts<P: AsRef<[u8]>>(parts: &[P]) -> Vec<u8> {
    let payload_len: usize = parts.iter().map(|part| 8 + part.as_ref().len()).sum();
    let mut buffer = Vec::with_capacity(8 + payload_len);
    buffer.extend_from_slice(&(parts.len() as u64).to_le_bytes());
    for part in parts {
        let bytes = part.as_ref();
        buffer.extend_from_slice(&(bytes.len() as u64).to_le_bytes());
        buffer.extend_from_slice(bytes);
    }
    buffer
}
