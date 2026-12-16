//! 分布式固定槽位公平分片租约池：提供 `ceil(N / alive)` 公平上限、`epoch` 护栏、
//! 本地提前过期主动断连与死节点接管租约，支撑外部稀缺长连槽位分配。

mod memory;
mod pool;
mod redis_store;
#[cfg(test)]
mod tests;
mod types;

pub use memory::MemorySlotLeaseStore;
pub use pool::SlotLeasePool;
pub use redis_store::RedisSlotLeaseStore;
pub use types::{
    SlotLease, SlotLeaseError, SlotLeaseFuture, SlotLeaseOptions, SlotLeaseReleaseReason,
    SlotLeaseStore, SlotPoolHeartbeat,
};
