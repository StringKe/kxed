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
#[cfg(feature = "mesh-iam")]
#[cfg_attr(docsrs, doc(cfg(feature = "mesh-iam")))]
pub mod iam;
mod iam_config;
pub mod plugin;
pub mod protocol;
mod registry;
mod replay;
mod session;
pub mod stream;
#[cfg(test)]
mod tests;
mod transport;
pub mod types;

pub use client::{MeshClient, MeshPeerClient};
pub use config::{
    MeshConfig, MeshIamConfig, MeshPeerConfig, DEFAULT_COMPRESSION_THRESHOLD_BYTES,
    DEFAULT_MAX_CONNECTIONS, DEFAULT_MAX_FRAME_BYTES, DEFAULT_MAX_IN_FLIGHT, DEFAULT_MESH_PATH,
    DEFAULT_PEER_CONNECTIONS, DEFAULT_STREAM_INITIAL_CREDITS, MAX_PEER_CONNECTIONS,
    MIN_FRAME_BYTES, MIN_PSK_BYTES,
};
pub use ctx::AppCtxMesh;
pub use error::MeshError;
#[cfg(any(feature = "security", feature = "auth"))]
pub(crate) use plugin::MeshEndpointPath;
pub use plugin::{MeshCapability, MeshPlugin};
pub use protocol::{MESH_PROTOCOL_VERSION, MESH_SUBPROTOCOL};
pub use stream::{MeshStream, MeshStreamReceiver, MeshStreamSender};
pub use types::{
    MeshBroadcastFailure, MeshBroadcastReport, MeshCaller, MeshDirection, MeshPeerInfo,
};
