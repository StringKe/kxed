use crate::auth::otp::OtpError;
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use sha2::{Digest, Sha256};
use std::borrow::Cow;
use subtle::ConstantTimeEq;

/// 验证码字符长度下限。
pub const MIN_CODE_LEN: usize = 4;
/// 验证码字符长度上限。
pub const MAX_CODE_LEN: usize = 128;
/// 高熵链接令牌随机字节数下限。
pub const MIN_TOKEN_BYTES: usize = 16;
/// 高熵链接令牌随机字节数上限。
pub const MAX_TOKEN_BYTES: usize = 64;
/// 业务场景标识 `purpose` 的最大字节数。
pub const MAX_PURPOSE_BYTES: usize = 64;
/// 目标标识 `target` 的最大字节数。
pub const MAX_TARGET_BYTES: usize = 256;
/// 附带 `metadata` 序列化为 JSON 后的最大字节数。
pub const MAX_METADATA_BYTES: usize = 4_096;
/// 避歧义大写字母与数字字符集（剔除 `0`、`O`、`1`、`I`、`L`，共 31 字符）。
pub const ALPHANUMERIC_UPPER_ALPHABET: &str = "23456789ABCDEFGHJKMNPQRSTUVWXYZ";

const NUMERIC_ALPHABET: &[u8] = b"0123456789";
const ALPHANUMERIC_ALPHABET: &[u8] =
    b"0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz";
const SALT_BYTES: usize = 16;
const MAX_CODE_INPUT_BYTES: usize = 256;
const HASH_DOMAIN: &[u8] = b"kxed-otp-v1\0";
const KEY_DOMAIN: &[u8] = b"kxed-otp-key-v1\0";

/// 一次性验证码或高熵链接令牌的编码格式。
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum OtpFormat {
    /// 纯数字验证码（`0-9`），默认 6 位。
    Numeric { len: usize },
    /// 避歧义大写字母与数字（剔除 `0/O/1/I/L`，31 字符）。
    AlphanumericUpper { len: usize },
    /// 大小写字母与数字（`0-9A-Za-z`，62 字符）。
    Alphanumeric { len: usize },
    /// 自定义可见 ASCII 字符集（至少 2 个不重复字符）。
    Custom { alphabet: String, len: usize },
    /// Base64URL 无填充高熵令牌（默认 32 字节，校验范围 `16..=64` 字节）。
    UrlToken { bytes: usize },
}

impl Default for OtpFormat {
    fn default() -> Self {
        Self::Numeric { len: 6 }
    }
}

impl OtpFormat {
    /// 创建纯数字验证码格式。
    pub fn numeric(len: usize) -> Self {
        Self::Numeric { len }
    }

    /// 创建避歧义大写字母与数字验证码格式。
    pub fn alphanumeric_upper(len: usize) -> Self {
        Self::AlphanumericUpper { len }
    }

    /// 创建大小写字母与数字验证码格式。
    pub fn alphanumeric(len: usize) -> Self {
        Self::Alphanumeric { len }
    }

    /// 创建自定义可见 ASCII 字符集格式。
    pub fn custom(alphabet: impl Into<String>, len: usize) -> Self {
        Self::Custom {
            alphabet: alphabet.into(),
            len,
        }
    }

    /// 创建 Base64URL 无填充高熵链接令牌格式。
    pub fn url_token(bytes: usize) -> Self {
        Self::UrlToken { bytes }
    }

    /// 该格式是否允许开启大小写不敏感校验（[`Self::UrlToken`] 始终强制区分大小写以保全高熵）。
    pub fn allows_case_insensitive(&self) -> bool {
        !matches!(self, Self::UrlToken { .. })
    }

    /// 校验格式长度与字符集合法性。
    pub fn validate(&self) -> Result<(), OtpError> {
        match self {
            Self::Numeric { len }
            | Self::AlphanumericUpper { len }
            | Self::Alphanumeric { len } => validate_code_len(*len),
            Self::Custom { alphabet, len } => {
                validate_code_len(*len)?;
                validate_custom_alphabet(alphabet)
            }
            Self::UrlToken { bytes } => {
                if !(MIN_TOKEN_BYTES..=MAX_TOKEN_BYTES).contains(bytes) {
                    return Err(OtpError::InvalidFormat {
                        reason: format!(
                            "url token bytes must be between {MIN_TOKEN_BYTES} and {MAX_TOKEN_BYTES}"
                        ),
                    });
                }
                Ok(())
            }
        }
    }

    pub(crate) fn generate(&self) -> Result<String, OtpError> {
        self.validate()?;
        match self {
            Self::Numeric { len } => sample_from_alphabet(NUMERIC_ALPHABET, *len),
            Self::AlphanumericUpper { len } => {
                sample_from_alphabet(ALPHANUMERIC_UPPER_ALPHABET.as_bytes(), *len)
            }
            Self::Alphanumeric { len } => sample_from_alphabet(ALPHANUMERIC_ALPHABET, *len),
            Self::Custom { alphabet, len } => sample_from_alphabet(alphabet.as_bytes(), *len),
            Self::UrlToken { bytes } => {
                let mut raw = vec![0_u8; *bytes];
                getrandom::fill(&mut raw).map_err(|_| OtpError::Entropy)?;
                Ok(URL_SAFE_NO_PAD.encode(raw))
            }
        }
    }
}

fn validate_code_len(len: usize) -> Result<(), OtpError> {
    if !(MIN_CODE_LEN..=MAX_CODE_LEN).contains(&len) {
        return Err(OtpError::InvalidFormat {
            reason: format!("code length must be between {MIN_CODE_LEN} and {MAX_CODE_LEN}"),
        });
    }
    Ok(())
}

fn validate_custom_alphabet(alphabet: &str) -> Result<(), OtpError> {
    if alphabet.len() < 2 {
        return Err(OtpError::InvalidFormat {
            reason: "custom alphabet must contain at least 2 unique visible ASCII characters"
                .to_owned(),
        });
    }
    let mut seen = [false; 128];
    for &byte in alphabet.as_bytes() {
        if !byte.is_ascii_graphic() {
            return Err(OtpError::InvalidFormat {
                reason: "custom alphabet must contain visible ASCII characters only".to_owned(),
            });
        }
        let slot = &mut seen[usize::from(byte)];
        if *slot {
            return Err(OtpError::InvalidFormat {
                reason: "custom alphabet must not contain duplicate characters".to_owned(),
            });
        }
        *slot = true;
    }
    Ok(())
}

/// 使用 CSPRNG 与拒绝采样从字符集无偏抽取 `len` 个字符，消除 `u8 % n` 的模偏差。
fn sample_from_alphabet(alphabet: &[u8], len: usize) -> Result<String, OtpError> {
    let cardinality = u16::try_from(alphabet.len()).map_err(|_| OtpError::InvalidFormat {
        reason: "alphabet size must not exceed 256".to_owned(),
    })?;
    let limit = 256_u16 - (256_u16 % cardinality);
    let mut output = Vec::with_capacity(len);
    let mut entropy = [0_u8; 64];
    while output.len() < len {
        getrandom::fill(&mut entropy).map_err(|_| OtpError::Entropy)?;
        for &byte in &entropy {
            if u16::from(byte) < limit {
                output.push(alphabet[usize::from(byte) % alphabet.len()]);
                if output.len() == len {
                    break;
                }
            }
        }
    }
    String::from_utf8(output).map_err(|_| OtpError::InvalidFormat {
        reason: "alphabet produced non-UTF-8 output".to_owned(),
    })
}

pub(crate) fn generate_salt() -> Result<String, OtpError> {
    let mut salt = [0_u8; SALT_BYTES];
    getrandom::fill(&mut salt).map_err(|_| OtpError::Entropy)?;
    Ok(const_hex::encode(salt))
}

/// 将 `purpose` 与 `target` 映射为定长 SHA-256 摘要，避免明文 PII 泄露到缓存键或引发键注入。
pub(crate) fn storage_key(purpose: &str, target: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(KEY_DOMAIN);
    hasher.update(purpose.as_bytes());
    hasher.update(b"\0");
    hasher.update(target.as_bytes());
    const_hex::encode(hasher.finalize())
}

pub(crate) fn hash_code(
    purpose: &str,
    target: &str,
    salt: &str,
    code: &str,
    case_insensitive: bool,
) -> String {
    let normalized: Cow<'_, str> = if case_insensitive {
        Cow::Owned(code.to_ascii_uppercase())
    } else {
        Cow::Borrowed(code)
    };
    let mut hasher = Sha256::new();
    hasher.update(HASH_DOMAIN);
    hasher.update(purpose.as_bytes());
    hasher.update(b"\0");
    hasher.update(target.as_bytes());
    hasher.update(b"\0");
    hasher.update(salt.as_bytes());
    hasher.update(b"\0");
    hasher.update(normalized.as_bytes());
    const_hex::encode(hasher.finalize())
}

pub(crate) fn verify_code_hash(
    expected_hash: &str,
    purpose: &str,
    target: &str,
    salt: &str,
    code: &str,
    case_insensitive: bool,
) -> bool {
    let candidate = hash_code(purpose, target, salt, code, case_insensitive);
    expected_hash.len() == candidate.len()
        && bool::from(expected_hash.as_bytes().ct_eq(candidate.as_bytes()))
}

pub(crate) fn validate_purpose(purpose: &str) -> Result<(), OtpError> {
    if purpose.is_empty()
        || purpose.len() > MAX_PURPOSE_BYTES
        || !purpose.bytes().all(|byte| byte.is_ascii_graphic())
    {
        return Err(OtpError::InvalidInput {
            reason: format!(
                "purpose must be 1..={MAX_PURPOSE_BYTES} visible ASCII bytes without whitespace"
            ),
        });
    }
    Ok(())
}

pub(crate) fn validate_target(target: &str) -> Result<(), OtpError> {
    if target.is_empty()
        || target.len() > MAX_TARGET_BYTES
        || target.trim() != target
        || target.bytes().any(|byte| byte < 0x20 || byte == 0x7f)
    {
        return Err(OtpError::InvalidInput {
            reason: format!(
                "target must be 1..={MAX_TARGET_BYTES} bytes without leading/trailing whitespace or control characters"
            ),
        });
    }
    Ok(())
}

pub(crate) fn validate_code_input(code: &str) -> Result<(), OtpError> {
    if code.is_empty()
        || code.len() > MAX_CODE_INPUT_BYTES
        || code.bytes().any(|byte| byte < 0x20 || byte == 0x7f)
    {
        return Err(OtpError::InvalidInput {
            reason: format!(
                "code must be 1..={MAX_CODE_INPUT_BYTES} bytes without control characters"
            ),
        });
    }
    Ok(())
}

pub(crate) fn validate_metadata(metadata: Option<&serde_json::Value>) -> Result<(), OtpError> {
    if let Some(value) = metadata {
        let encoded = serde_json::to_vec(value).map_err(|error| OtpError::InvalidInput {
            reason: format!("metadata is not serializable: {error}"),
        })?;
        if encoded.len() > MAX_METADATA_BYTES {
            return Err(OtpError::InvalidInput {
                reason: format!(
                    "metadata exceeds maximum serialized size of {MAX_METADATA_BYTES} bytes"
                ),
            });
        }
    }
    Ok(())
}
