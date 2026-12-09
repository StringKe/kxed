//! 统一冷却窗口去重原语：复用 `Cache`（Local / Redis / SQL 三后端），避免各业务与 Redis 插件重复维护冷却逻辑。

use crate::cache::claim::now_ms;
use crate::cache::{Cache, CacheError};
use std::fmt;
use std::time::Duration;

const DEFAULT_SEGMENT: &str = "cooldown";

/// 告警、通知或事件的冷却窗口去重器，底层复用 [`Cache`]（自动继承 Local / Redis / SQL 后端与命名空间）。
#[derive(Clone)]
pub struct CooldownDeduper {
    cache: Cache,
    prefix: String,
}

impl fmt::Debug for CooldownDeduper {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("CooldownDeduper")
            .field("prefix", &self.prefix)
            .finish()
    }
}

impl CooldownDeduper {
    /// 基于共享 [`Cache`] 创建冷却去重器，默认键前缀为 `cooldown`。
    pub fn new(cache: Cache) -> Self {
        Self {
            cache,
            prefix: DEFAULT_SEGMENT.to_owned(),
        }
    }

    /// 设置业务命名空间（拼接为 `<namespace>:cooldown`），隔离不同告警/事件域的冷却键。
    pub fn with_namespace(mut self, namespace: impl Into<String>) -> Self {
        let raw = namespace.into();
        let trimmed = raw.trim().trim_end_matches(':');
        self.prefix = if trimmed.is_empty() {
            DEFAULT_SEGMENT.to_owned()
        } else {
            format!("{trimmed}:{DEFAULT_SEGMENT}")
        };
        self
    }

    /// 显式覆盖完整键前缀（自动去除尾部冒号），最终键名为 `<prefix>:<key>`。
    pub fn with_key_prefix(mut self, prefix: impl Into<String>) -> Self {
        let raw = prefix.into();
        let trimmed = raw.trim().trim_end_matches(':');
        self.prefix = if trimmed.is_empty() {
            DEFAULT_SEGMENT.to_owned()
        } else {
            trimmed.to_owned()
        };
        self
    }

    /// 返回当前生效的键前缀（不含尾部冒号）。
    pub fn key_prefix(&self) -> &str {
        &self.prefix
    }

    /// 尝试进入冷却周期：首次或已过期时原子写入到期时间并返回 `Ok(true)`，冷却期内返回 `Ok(false)`；
    /// `key` 为空或 `cooldown` 为零时返回 `Err(CacheError::InvalidArgument)`。
    pub async fn try_acquire(&self, key: &str, cooldown: Duration) -> Result<bool, CacheError> {
        let full_key = self.build_key(key)?;
        if cooldown.is_zero() {
            return Err(CacheError::InvalidArgument);
        }
        let duration_ms = cooldown.as_millis().max(1);
        for _ in 0..2 {
            let now = now_ms();
            let deadline = now.saturating_add(duration_ms);
            let payload = deadline.to_le_bytes();
            if self
                .cache
                .insert_if_absent(full_key.clone(), payload.as_slice(), cooldown)
                .await?
            {
                return Ok(true);
            }
            let Some(existing) = self.cache.get(&full_key).await? else {
                continue;
            };
            match decode_deadline(&existing) {
                Some(existing_deadline) if existing_deadline > now => return Ok(false),
                _ => {
                    if self
                        .cache
                        .compare_and_swap(
                            full_key.clone(),
                            Some(existing.as_ref()),
                            payload.as_slice(),
                            cooldown,
                        )
                        .await?
                    {
                        return Ok(true);
                    }
                }
            }
        }
        Ok(false)
    }

    /// 查询 `key` 当前剩余冷却时间；不存在或已过期时返回 `Ok(None)`。
    pub async fn remaining(&self, key: &str) -> Result<Option<Duration>, CacheError> {
        let full_key = self.build_key(key)?;
        let Some(existing) = self.cache.get(&full_key).await? else {
            return Ok(None);
        };
        let Some(deadline) = decode_deadline(&existing) else {
            return Ok(None);
        };
        let now = now_ms();
        if deadline > now {
            let remaining = (deadline - now).min(u64::MAX as u128) as u64;
            Ok(Some(Duration::from_millis(remaining)))
        } else {
            Ok(None)
        }
    }

    /// 主动解除 `key` 的冷却状态，使下一次 [`try_acquire`](Self::try_acquire) 可立即通过。
    pub async fn clear(&self, key: &str) -> Result<(), CacheError> {
        let full_key = self.build_key(key)?;
        self.cache.invalidate(&full_key).await
    }

    fn build_key(&self, key: &str) -> Result<String, CacheError> {
        if key.is_empty() {
            return Err(CacheError::InvalidArgument);
        }
        Ok(format!("{}:{key}", self.prefix))
    }
}

impl Cache {
    /// 基于当前 [`Cache`] 构造默认命名空间的 [`CooldownDeduper`]。
    pub fn cooldown(&self) -> CooldownDeduper {
        CooldownDeduper::new(self.clone())
    }

    /// 使用默认 `cooldown` 命名空间尝试进入冷却周期。
    pub async fn try_cooldown(&self, key: &str, cooldown: Duration) -> Result<bool, CacheError> {
        self.cooldown().try_acquire(key, cooldown).await
    }

    /// 查询默认 `cooldown` 命名空间下 `key` 的剩余冷却时间。
    pub async fn cooldown_remaining(&self, key: &str) -> Result<Option<Duration>, CacheError> {
        self.cooldown().remaining(key).await
    }

    /// 主动清除默认 `cooldown` 命名空间下 `key` 的冷却状态。
    pub async fn clear_cooldown(&self, key: &str) -> Result<(), CacheError> {
        self.cooldown().clear(key).await
    }
}

fn decode_deadline(bytes: &[u8]) -> Option<u128> {
    let raw: [u8; 16] = bytes.try_into().ok()?;
    Some(u128::from_le_bytes(raw))
}
