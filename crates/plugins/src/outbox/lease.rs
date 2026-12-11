//! 多副本安全的 Outbox 租约拥有者与轮次令牌生成器。

use std::collections::hash_map::RandomState;
use std::hash::{BuildHasher, Hash, Hasher};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

static OWNER_SEQUENCE: AtomicU64 = AtomicU64::new(1);

fn unique_suffix() -> String {
    let seq = OWNER_SEQUENCE.fetch_add(1, Ordering::Relaxed);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_nanos());
    let mut hasher = RandomState::new().build_hasher();
    std::process::id().hash(&mut hasher);
    nanos.hash(&mut hasher);
    seq.hash(&mut hasher);
    format!("{:016x}-{seq}", hasher.finish())
}

/// 单个 Outbox Relay / Store 实例的租约拥有者标识，负责为每轮认领签发唯一令牌。
#[derive(Debug, Clone)]
pub struct LeaseOwner {
    prefix: String,
    rounds: Arc<AtomicU64>,
}

impl LeaseOwner {
    /// 生成进程内与跨实例均不碰撞的默认租约拥有者标识。
    pub fn generated(tag: &str) -> Self {
        Self::with_prefix(tag)
    }

    /// 使用调用方指定前缀（如 `instance_id`）并附加随机+原子唯一后缀构造租约拥有者，避免多副本复用静态标识碰撞。
    pub fn with_prefix(prefix: impl Into<String>) -> Self {
        let raw = prefix.into();
        let suffix = unique_suffix();
        let prefix = if raw.is_empty() {
            suffix
        } else {
            format!("{raw}-{suffix}")
        };
        Self {
            prefix,
            rounds: Arc::new(AtomicU64::new(0)),
        }
    }

    /// 租约令牌前缀（含实例唯一后缀）。
    pub fn prefix(&self) -> &str {
        &self.prefix
    }

    /// 签发下一轮认领令牌，格式为 `<prefix>:<round>`。
    pub fn next_token(&self) -> String {
        let seq = self.rounds.fetch_add(1, Ordering::Relaxed);
        format!("{}:{seq}", self.prefix)
    }
}

#[cfg(test)]
mod tests {
    use super::LeaseOwner;

    #[test]
    fn tokens_are_monotonic_and_prefixed() {
        let owner = LeaseOwner::with_prefix("svc-a");
        assert!(owner.prefix().starts_with("svc-a-"));
        assert_eq!(owner.next_token(), format!("{}:0", owner.prefix()));
        assert_eq!(owner.next_token(), format!("{}:1", owner.prefix()));
    }

    #[test]
    fn generated_owners_are_distinct() {
        let a = LeaseOwner::generated("outbox");
        let b = LeaseOwner::generated("outbox");
        assert_ne!(a.prefix(), b.prefix());
    }

    #[test]
    fn static_prefix_owners_are_distinct_and_clones_share_rounds() {
        let a = LeaseOwner::with_prefix("svc-a");
        let b = LeaseOwner::with_prefix("svc-a");
        assert_ne!(a.prefix(), b.prefix());

        let cloned = a.clone();
        assert_eq!(a.next_token(), format!("{}:0", a.prefix()));
        assert_eq!(cloned.next_token(), format!("{}:1", a.prefix()));
        assert_eq!(a.next_token(), format!("{}:2", a.prefix()));
    }
}
