use sha2::{Digest, Sha256};
use std::fmt;
use std::str::FromStr;
use tower_sessions::session::Id;

/// backend 存取 record 用的键：cookie 里 session id 的 SHA-256 摘要。
/// 存储与备份里只有摘要，读到库也拼不出可用的 cookie；与 token 只存摘要同一口径。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct SessionKey([u8; 32]);

impl SessionKey {
    /// 同一个 session id 总得到同一个键，`cycle_id` 换出新 id 后键随之改变。
    pub fn of(id: &Id) -> Self {
        Self(Sha256::digest(id.to_string().as_bytes()).into())
    }
}

/// 64 位小写十六进制，与 SQL 的 `id` 列、Redis 键和认证记录的 `cookie_id` 一致。
impl fmt::Display for SessionKey {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&const_hex::encode(self.0))
    }
}

/// 只接受 [`Display`](fmt::Display) 写出的 64 位小写十六进制。
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ParseSessionKeyError;

impl fmt::Display for ParseSessionKeyError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("a session key is 64 lowercase hex digits")
    }
}

impl std::error::Error for ParseSessionKeyError {}

impl FromStr for SessionKey {
    type Err = ParseSessionKeyError;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        if text.len() != 64 || text.bytes().any(|byte| byte.is_ascii_uppercase()) {
            return Err(ParseSessionKeyError);
        }
        let mut bytes = [0_u8; 32];
        const_hex::decode_to_slice(text, &mut bytes).map_err(|_| ParseSessionKeyError)?;
        Ok(Self(bytes))
    }
}
