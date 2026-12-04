//! 多 kxed 实例内网双向对等互联插件（`/_mesh/v1`，子协议 `kxed-mesh-v1`）。
//! 在单条全双工对称多路复用 WebSocket 长连接上同时支持同步 RPC、异步通知、双向实时流与反向调用。

mod auth;
pub mod client;
pub mod config;
pub mod ctx;
pub mod error;
mod handlers;
#[cfg(feature = "mesh-iam")]
#[cfg_attr(docsrs, doc(cfg(feature = "mesh-iam")))]
pub mod iam;
pub mod plugin;
pub mod protocol;
mod registry;
mod session;
pub mod stream;
#[cfg(test)]
mod tests;
mod transport;
pub mod types;

pub use client::{MeshClient, MeshPeerClient};
pub use config::{
    MeshConfig, MeshPeerConfig, DEFAULT_MAX_FRAME_BYTES, DEFAULT_MAX_IN_FLIGHT, DEFAULT_MESH_PATH,
    DEFAULT_STREAM_INITIAL_CREDITS, MIN_FRAME_BYTES, MIN_PSK_BYTES,
};
pub use ctx::AppCtxMesh;
pub use error::MeshError;
pub use plugin::{MeshCapability, MeshPlugin};
pub use protocol::{MESH_PROTOCOL_VERSION, MESH_SUBPROTOCOL};
pub use stream::{MeshStream, MeshStreamReceiver, MeshStreamSender};
pub use types::{
    MeshBroadcastFailure, MeshBroadcastReport, MeshCaller, MeshDirection, MeshPeerInfo,
};
