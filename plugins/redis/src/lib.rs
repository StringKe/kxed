//! 为 kxed 提供基于 Fred 的 Redis 与 Valkey lifecycle。

#![cfg_attr(docsrs, feature(doc_cfg))]

const _: () = fred::REQUIRES_KXED_PATCH_CRATES_IO_IN_ROOT_CARGO_TOML; // 上游 fred 没有这个常量：漏配 [patch.crates-io] 时在这里编译失败。

mod config;
mod connections;
mod health;
mod plugin;
mod tls;
mod url;

pub use config::RedisConfig;
#[cfg(feature = "replicas")]
#[cfg_attr(docsrs, doc(cfg(feature = "replicas")))]
pub use config::ReplicaSection;
pub use fred;
pub use fred::clients::Pool as RedisPool;
pub use plugin::{RedisCapability, RedisPlugin};

#[cfg(test)]
mod tests;
