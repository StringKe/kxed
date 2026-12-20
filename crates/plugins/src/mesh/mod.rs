//! 多 kxed 实例内外网双向对等互联插件（`/_mesh/v1`，子协议 `kxed-mesh-v1`）。
//! 在单条或多条全双工对称多路复用 WebSocket/WSS 长连接上支持同步 RPC、异步通知、双向实时流与反向调用。

mod auth;
pub mod client;
mod codec;
pub mod config;
pub mod ctx;
pub mod error;
mod guard;
mod handlers;
mod listener;
pub mod plugin;
pub mod protocol;
mod registry;
mod replay;
mod session;
pub mod stream;
#[cfg(test)]
mod tests;
mod trace;
mod transport;
pub mod types;

pub use client::{MeshClient, MeshPeerClient, DEFAULT_BROADCAST_CONCURRENCY};
pub use config::{
    MeshConfig, MeshDialMode, MeshE2eMode, MeshPeerConfig, MeshTlsConfig,
    DEFAULT_COMPRESSION_THRESHOLD_BYTES, DEFAULT_DNS_REFRESH_INTERVAL_SECS,
    DEFAULT_MAX_CONNECTIONS, DEFAULT_MAX_FRAME_BYTES, DEFAULT_MAX_IN_FLIGHT, DEFAULT_MESH_PATH,
    DEFAULT_PEER_CONNECTIONS, DEFAULT_STREAM_INITIAL_CREDITS, MAX_INSTANCE_ID_BYTES,
    MAX_PEER_CONNECTIONS, MAX_PEER_TOTAL_CONNECTIONS, MIN_FRAME_BYTES, MIN_PSK_BYTES,
};
pub use ctx::AppCtxMesh;
pub use error::MeshError;
#[cfg(test)]
pub(crate) use handlers::test_mesh_loopback_pair;
pub use plugin::{MeshBoundAddr, MeshCapability, MeshPlugin};
pub use protocol::{CAP_E2E_REQUIRED, CAP_E2E_SUPPORTED, MESH_PROTOCOL_VERSION, MESH_SUBPROTOCOL};
pub use stream::{MeshStream, MeshStreamReceiver, MeshStreamSender};
pub use types::{
    MeshBroadcastFailure, MeshBroadcastReport, MeshCaller, MeshDirection, MeshInstanceInfo,
    MeshPeerInfo,
};
