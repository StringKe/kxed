//! 确定性百分比灰度分桶：按 `(subject, salt)` 映射到 `0..100` 稳定桶号，支撑客户端渐进放量。

use sha2::{Digest, Sha256};

/// 计算主体在指定盐值下的确定性灰度桶号（`0..100`）。
pub fn rollout_bucket(subject: &str, salt: &str) -> u8 {
    let mut hasher = Sha256::new();
    hasher.update(salt.as_bytes());
    hasher.update(b":");
    hasher.update(subject.as_bytes());
    let digest = hasher.finalize();
    let head = u64::from_be_bytes([
        digest[0], digest[1], digest[2], digest[3], digest[4], digest[5], digest[6], digest[7],
    ]);
    (head % 100) as u8
}

/// 百分比灰度分桶配置（`percentage` 裁剪至 `0..=100`）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeliveryRollout {
    percentage: u8,
    salt: String,
}

impl DeliveryRollout {
    pub fn new(percentage: u8, salt: impl Into<String>) -> Self {
        Self {
            percentage: percentage.min(100),
            salt: salt.into(),
        }
    }

    pub fn percentage(&self) -> u8 {
        self.percentage
    }

    pub fn salt(&self) -> &str {
        &self.salt
    }

    /// 判定给定主体（如设备 ID、租户 ID、用户 ID）是否命中本次灰度放量。
    pub fn includes(&self, subject: &str) -> bool {
        match self.percentage {
            0 => false,
            100.. => true,
            pct => rollout_bucket(subject, &self.salt) < pct,
        }
    }

    /// 按命中结果在候选版本与兜底版本间二选一。
    pub fn select<'a, T>(&self, subject: &str, candidate: &'a T, fallback: &'a T) -> &'a T {
        if self.includes(subject) {
            candidate
        } else {
            fallback
        }
    }
}
