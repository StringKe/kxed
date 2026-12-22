//! 全副本跨进程广播通道：面向多 `web` + 多 `worker` 同应用的实时推送与缓存失效广播。
//! 与 `Mesh::notify_ack` / Outbox / Task（1-of-N 消费）明确区分：每次发布由全部在线订阅副本接收；
//! 有 Redis 时自动走 Pub/Sub（Cluster 优先 `SPUBLISH`/`SSUBSCRIBE` 并在不支持时回退），无 Redis 时自动降级进程内广播。

mod bus;
mod channel;
mod ctx;
mod envelope;
#[cfg(test)]
mod mock_server;
mod protocol;
mod stop;
mod subscriber;
mod subscription;
#[cfg(test)]
mod tests;
mod types;

pub use bus::BroadcastBus;
pub use channel::{broadcast_channel_name, BroadcastChannelName};
pub use ctx::AppCtxBroadcast;
pub use subscription::{BroadcastSubscription, RawBroadcastSubscription};
pub use types::{
    BroadcastError, BroadcastEvent, BroadcastSubscribeOptions, DEFAULT_BROADCAST_CAPACITY,
};
