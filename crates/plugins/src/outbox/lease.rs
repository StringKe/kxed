//! 多副本安全的 Outbox 租约拥有者与轮次令牌生成器。

use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

static OWNER_SEQUENCE: AtomicU64 = AtomicU64::new(1);

/// 单个 Outbox Relay / Store 实例的租约拥有者标识，负责为每轮认领签发唯一令牌。
#[derive(Debug)]
pub struct LeaseOwner {
    prefix: String,
    rounds: AtomicU64,
}

impl LeaseOwner {
    /// 生成进程内与跨实例均不碰撞的默认租约拥有者标识。
    pub fn generated(tag: &str) -> Self {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |elapsed| elapsed.as_nanos());
        let seq = OWNER_SEQUENCE.fetch_add(1, Ordering::Relaxed);
        let prefix = if tag.is_empty() {
            format!("{:x}-{:x}-{seq}", std::process::id(), nanos)
        } else {
            format!("{tag}-{:x}-{:x}-{seq}", std::process::id(), nanos)
        };
        Self {
            prefix,
            rounds: AtomicU64::new(0),
        }
    }

    /// 使用调用方显式指定的前缀（如 `instance_id`）构造租约拥有者。
    pub fn with_prefix(prefix: impl Into<String>) -> Self {
        Self {
            prefix: prefix.into(),
            rounds: AtomicU64::new(0),
        }
    }

    /// 租约令牌前缀。
    pub fn prefix(&self) -> &str {
        &self.prefix
    }

    /// 签发下一轮认领令牌，格式为 `<prefix>:<round>`。
    pub fn next_token(&self) -> String {
        let seq = self.rounds.fetch_add(1, Ordering::Relaxed);
        format!("{}:{seq}", self.prefix)
    }
}

impl Clone for LeaseOwner {
    fn clone(&self) -> Self {
        Self {
            prefix: self.prefix.clone(),
            rounds: AtomicU64::new(self.rounds.load(Ordering::Relaxed)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::LeaseOwner;

    #[test]
    fn tokens_are_monotonic_and_prefixed() {
        let owner = LeaseOwner::with_prefix("svc-a");
        assert_eq!(owner.prefix(), "svc-a");
        assert_eq!(owner.next_token(), "svc-a:0");
        assert_eq!(owner.next_token(), "svc-a:1");
    }

    #[test]
    fn generated_owners_are_distinct() {
        let a = LeaseOwner::generated("outbox");
        let b = LeaseOwner::generated("outbox");
        assert_ne!(a.prefix(), b.prefix());
    }
}
