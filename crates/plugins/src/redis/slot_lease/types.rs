use std::fmt;
use std::future::Future;
use std::pin::Pin;
use std::time::Duration;

use crate::redis::RedisError;

/// `SlotLeaseStore` 异步方法返回类型。
pub type SlotLeaseFuture<'a, T> =
    Pin<Box<dyn Future<Output = Result<T, SlotLeaseError>> + Send + 'a>>;

/// 分布式槽位租约池参数。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SlotLeaseOptions {
    pub lease_duration: Duration,
    pub renew_interval: Duration,
    pub local_deadline: Duration,
    pub node_ttl: Duration,
    pub takeover_ttl: Duration,
    pub rebalance_pause: Duration,
    pub key_prefix: String,
}

impl Default for SlotLeaseOptions {
    fn default() -> Self {
        Self {
            lease_duration: Duration::from_secs(5),
            renew_interval: Duration::from_secs(1),
            local_deadline: Duration::from_millis(3_500),
            node_ttl: Duration::from_secs(5),
            takeover_ttl: Duration::from_secs(10),
            rebalance_pause: Duration::from_secs(5),
            key_prefix: "kxed:slot_lease".to_owned(),
        }
    }
}

impl SlotLeaseOptions {
    value_builders! {
        #[must_use]
        with_lease_duration(duration: Duration) => lease_duration = duration;
        #[must_use]
        with_renew_interval(interval: Duration) => renew_interval = interval;
        #[must_use]
        with_local_deadline(deadline: Duration) => local_deadline = deadline;
        #[must_use]
        with_node_ttl(ttl: Duration) => node_ttl = ttl;
        #[must_use]
        with_takeover_ttl(ttl: Duration) => takeover_ttl = ttl;
        #[must_use]
        with_rebalance_pause(pause: Duration) => rebalance_pause = pause;
        #[must_use]
        with_key_prefix(prefix: impl Into<String>) => key_prefix = prefix.into();
    }

    pub fn validate(&self) -> Result<(), SlotLeaseError> {
        if self.lease_duration.is_zero() {
            return Err(SlotLeaseError::InvalidConfig(
                "lease_duration must be greater than zero".to_owned(),
            ));
        }
        if self.renew_interval.is_zero() {
            return Err(SlotLeaseError::InvalidConfig(
                "renew_interval must be greater than zero".to_owned(),
            ));
        }
        if self.local_deadline.is_zero() || self.local_deadline >= self.lease_duration {
            return Err(SlotLeaseError::InvalidConfig(
                "local_deadline must be positive and strictly less than lease_duration".to_owned(),
            ));
        }
        if self.node_ttl.is_zero() || self.takeover_ttl.is_zero() {
            return Err(SlotLeaseError::InvalidConfig(
                "node_ttl and takeover_ttl must be greater than zero".to_owned(),
            ));
        }
        if self.key_prefix.trim().is_empty() {
            return Err(SlotLeaseError::InvalidConfig(
                "key_prefix must not be empty".to_owned(),
            ));
        }
        Ok(())
    }
}

/// 单个已获批槽位的租约凭据。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SlotLease {
    pub pool: String,
    pub slot: u16,
    pub node_id: String,
    pub epoch: u64,
    pub holder: String,
}

impl SlotLease {
    pub fn new(pool: impl Into<String>, slot: u16, node_id: impl Into<String>, epoch: u64) -> Self {
        let node_id = node_id.into();
        let holder = format!("{node_id}:{epoch}");
        Self {
            pool: pool.into(),
            slot,
            node_id,
            epoch,
            holder,
        }
    }
}

/// 槽位租约续期循环退出原因。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SlotLeaseReleaseReason {
    /// 续约返回失效，或超过 `local_deadline` 本地提前主动断连防双活。
    LeaseLost,
    /// 本节点持有槽位数超过 `ceil(N / alive)` 公平上限且本槽位为最高编号，主动让出重平衡。
    Rebalance,
    /// 调用方通过取消信号主动关闭该槽位。
    Closed,
}

/// 一次节点心跳与存活发现的快照。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SlotPoolHeartbeat {
    pub alive_nodes: usize,
    pub dead_nodes: Vec<String>,
}

/// 槽位租约池错误。
#[derive(Debug)]
#[non_exhaustive]
pub enum SlotLeaseError {
    InvalidConfig(String),
    Redis(RedisError),
    Store(String),
}

impl fmt::Display for SlotLeaseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidConfig(reason) => write!(f, "slot lease invalid config: {reason}"),
            Self::Redis(error) => write!(f, "slot lease redis error: {error}"),
            Self::Store(reason) => write!(f, "slot lease store error: {reason}"),
        }
    }
}

impl std::error::Error for SlotLeaseError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Redis(error) => Some(error),
            _ => None,
        }
    }
}

impl From<RedisError> for SlotLeaseError {
    fn from(error: RedisError) -> Self {
        Self::Redis(error)
    }
}

/// 槽位租约池底层原子存储契约（支持内存参考实现与 Redis/Valkey 分布式实现）。
pub trait SlotLeaseStore: Send + Sync + 'static {
    fn next_epoch<'a>(&'a self, pool: &'a str, slot: u16) -> SlotLeaseFuture<'a, u64>;

    fn acquire_slot<'a>(
        &'a self,
        pool: &'a str,
        slot: u16,
        holder: &'a str,
        ttl: Duration,
    ) -> SlotLeaseFuture<'a, bool>;

    fn renew_slot<'a>(
        &'a self,
        pool: &'a str,
        slot: u16,
        holder: &'a str,
        ttl: Duration,
    ) -> SlotLeaseFuture<'a, bool>;

    fn release_slot<'a>(
        &'a self,
        pool: &'a str,
        slot: u16,
        holder: &'a str,
    ) -> SlotLeaseFuture<'a, bool>;

    fn slot_holder<'a>(&'a self, pool: &'a str, slot: u16) -> SlotLeaseFuture<'a, Option<String>>;

    fn register_node<'a>(&'a self, pool: &'a str, node_id: &'a str) -> SlotLeaseFuture<'a, ()>;

    fn heartbeat_node<'a>(
        &'a self,
        pool: &'a str,
        node_id: &'a str,
        ttl: Duration,
    ) -> SlotLeaseFuture<'a, ()>;

    fn list_nodes<'a>(&'a self, pool: &'a str) -> SlotLeaseFuture<'a, Vec<String>>;

    fn is_node_alive<'a>(&'a self, pool: &'a str, node_id: &'a str) -> SlotLeaseFuture<'a, bool>;

    fn forget_node<'a>(&'a self, pool: &'a str, node_id: &'a str) -> SlotLeaseFuture<'a, ()>;

    fn hold_takeover<'a>(
        &'a self,
        pool: &'a str,
        dead_node: &'a str,
        owner: &'a str,
        ttl: Duration,
    ) -> SlotLeaseFuture<'a, bool>;

    fn release_takeover<'a>(
        &'a self,
        pool: &'a str,
        dead_node: &'a str,
        owner: &'a str,
    ) -> SlotLeaseFuture<'a, ()>;
}
