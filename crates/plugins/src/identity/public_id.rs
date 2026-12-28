//! 可插拔对外编号（`public_id`）发号器：内置随机数字串、递增工号与带前缀高熵短码，碰撞时事务内自动重试。

use crate::identity::error::IdentityError;
use crate::identity::model::UserKind;
use std::sync::atomic::{AtomicU64, Ordering};

/// 对外公开编号发号器契约（与内部雪花主键 `id` 彻底解耦，互不推导）。
pub trait PublicIdGenerator: Send + Sync + 'static {
    /// 为指定体系与主体类型生成候选 `public_id`（1..=32 ASCII 字符）。
    fn next_public_id(&self, realm_id: &str, kind: UserKind) -> Result<String, IdentityError>;
}

/// 固定位数随机十进制数字发号器（如 C 端 8 位随机用户号，首位非 0）。
#[derive(Clone, Debug)]
pub struct RandomDigitsGenerator {
    digits: usize,
}

impl RandomDigitsGenerator {
    /// 创建 `digits` 位随机数字发号器（允许范围 `6..=18`，默认 `8`）。
    pub fn new(digits: usize) -> Self {
        Self {
            digits: digits.clamp(6, 18),
        }
    }
}

impl Default for RandomDigitsGenerator {
    fn default() -> Self {
        Self::new(8)
    }
}

impl PublicIdGenerator for RandomDigitsGenerator {
    fn next_public_id(&self, _realm_id: &str, _kind: UserKind) -> Result<String, IdentityError> {
        let mut bytes = [0u8; 8];
        kxed_utils::crypto::fill_random_bytes(&mut bytes)
            .map_err(|err| IdentityError::unavailable(err.to_string()))?;
        let raw = u64::from_be_bytes(bytes);
        let base = 10_u64.pow((self.digits - 1) as u32);
        let span = base.saturating_mul(9);
        let value = base + (raw % span);
        Ok(value.to_string())
    }
}

/// 起始偏移递增数字发号器（如内部员工工号从 `101000` 起递增）。
#[derive(Debug)]
pub struct SequentialGenerator {
    prefix: String,
    counter: AtomicU64,
}

impl SequentialGenerator {
    /// 创建从 `start_from` 起递增的发号器（可选前缀，空前缀表示纯数字工号）。
    pub fn new(start_from: u64, prefix: impl Into<String>) -> Self {
        Self {
            prefix: prefix.into(),
            counter: AtomicU64::new(start_from),
        }
    }

    /// 推进起始水位（用于启动时对齐库内最大存量编号）。
    pub fn advance_at_least(&self, min_next: u64) {
        self.counter.fetch_max(min_next, Ordering::AcqRel);
    }
}

impl PublicIdGenerator for SequentialGenerator {
    fn next_public_id(&self, _realm_id: &str, _kind: UserKind) -> Result<String, IdentityError> {
        let next = self.counter.fetch_add(1, Ordering::AcqRel);
        if self.prefix.is_empty() {
            Ok(next.to_string())
        } else {
            Ok(format!("{}{next}", self.prefix))
        }
    }
}

/// 带前缀时间戳+随机熵短码发号器（类似 ULID，毫秒时间戳在前，同一毫秒内无序，碰撞概率极低）。
#[derive(Clone, Debug)]
pub struct PrefixedRandomGenerator {
    prefix: String,
}

impl PrefixedRandomGenerator {
    pub fn new(prefix: impl Into<String>) -> Self {
        Self {
            prefix: prefix.into(),
        }
    }
}

impl Default for PrefixedRandomGenerator {
    fn default() -> Self {
        Self::new("u_")
    }
}

impl PublicIdGenerator for PrefixedRandomGenerator {
    fn next_public_id(&self, _realm_id: &str, _kind: UserKind) -> Result<String, IdentityError> {
        let mut rand_bytes = [0u8; 8];
        kxed_utils::crypto::fill_random_bytes(&mut rand_bytes)
            .map_err(|err| IdentityError::unavailable(err.to_string()))?;
        let ts_ms = kxed_core::clock::now_unix_ms_i64().max(0) as u64;
        let combined = format!("{ts_ms:011x}{}", const_hex::encode(rand_bytes));
        let max_body = 32usize.saturating_sub(self.prefix.len());
        let body = &combined[..combined.len().min(max_body)];
        Ok(format!("{}{body}", self.prefix))
    }
}
