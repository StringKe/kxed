use sha2::{Digest, Sha256};
use std::fmt;
use std::str::FromStr;
use tower_sessions_core::session::Id;

/// 会话存储键：对客户端 Cookie 中的会话 `Id` 计算得到的 SHA-256 摘要。
/// 数据库与缓存仅保存单向摘要，存储快照泄露无法还原出可用的客户端会话 Cookie。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct SessionKey([u8; 32]);

impl SessionKey {
    /// 计算会话 `id` 对应的唯一摘要键；会话轮换生成新 `Id` 后摘要随之改变。
    pub fn of(id: &Id) -> Self {
        Self(Sha256::digest(id.to_string().as_bytes()).into())
    }

    pub(crate) fn stripe(&self, mask: usize) -> usize {
        usize::from(self.0[0]) & mask
    }
}

/// 格式化为 64 位小写十六进制字符串，与 SQL `id` 列及 Redis 键后缀一致。
impl fmt::Display for SessionKey {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&const_hex::encode(self.0))
    }
}

/// 解析 [`SessionKey`] 失败：输入不是 64 位小写十六进制字符串。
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
