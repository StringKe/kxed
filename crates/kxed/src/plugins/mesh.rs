#[cfg(feature = "mesh-iam")]
#[cfg_attr(docsrs, doc(cfg(feature = "mesh-iam")))]
pub use kxed_plugins::mesh::iam;
pub use kxed_plugins::mesh::{
    AppCtxMesh, MeshBroadcastFailure, MeshBroadcastReport, MeshCaller, MeshCapability, MeshClient,
    MeshConfig, MeshDirection, MeshError, MeshIamConfig, MeshPeerClient, MeshPeerConfig,
    MeshPeerInfo, MeshPlugin, MeshStream, MeshStreamReceiver, MeshStreamSender,
    DEFAULT_COMPRESSION_THRESHOLD_BYTES, DEFAULT_MAX_CONNECTIONS, DEFAULT_MAX_FRAME_BYTES,
    DEFAULT_MAX_IN_FLIGHT, DEFAULT_MESH_PATH, DEFAULT_PEER_CONNECTIONS,
    DEFAULT_STREAM_INITIAL_CREDITS, MAX_PEER_CONNECTIONS, MESH_PROTOCOL_VERSION, MESH_SUBPROTOCOL,
    MIN_FRAME_BYTES, MIN_PSK_BYTES,
};
