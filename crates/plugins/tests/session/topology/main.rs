//! `session.backend = "redis"` 在真实 Redis Cluster 上的读写、过期、撤销、`session stat` 计数与主节点故障切换；拓扑由仓库根 `compose.yaml` 的 `redis-cluster` profile 提供，由 `cargo xtask services rounds --only redis-cluster` 运行。

#![cfg(feature = "session-redis")]

mod cluster;
#[path = "../../common/redis_topology/mod.rs"]
mod redis_topology;
