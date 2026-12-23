use crate::mesh::codec::ENVELOPE_RESERVE_BYTES;
use crate::mesh::error::{MeshError, RemoteError};
use serde::{Deserialize, Serialize};

/// WebSocket 握手子协议名。
pub const MESH_SUBPROTOCOL: &str = "kxed-mesh-v1";
/// 当前 Mesh 协议版本号。
pub const MESH_PROTOCOL_VERSION: u16 = 2;
/// 能力位：支持应用层端到端 AEAD 加密（ChaCha20-Poly1305）。
pub const CAP_E2E_SUPPORTED: u64 = 1 << 0;
/// 能力位：强制要求应用层端到端 AEAD 加密（对端未置 `CAP_E2E_SUPPORTED` 时握手 fail-closed 拒绝）。
pub const CAP_E2E_REQUIRED: u64 = 1 << 1;
/// 能力位：对端是 web 角色，它的 worker 不监听、按同一份 `peers` 自己拨出。只影响互拨告警，不参与协商。
pub(crate) const CAP_WORKERS_DIAL: u64 = 1 << 2;

/// 握手拒绝的结构化机器原因码。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum HelloRejectCode {
    AuthFailed,
    PeerNotAllowed,
    ReplayedNonce,
    ProtocolMismatch,
    CapabilityMismatch,
    InstanceIdConflict,
    StaleEpoch,
    DuplicateDirection,
}

/// 双向握手帧：交换服务身份、实例 ID、进程启动 ID、拨号泳道/代次、能力位、时间戳、随机数与 `blake3` keyed-MAC。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct HelloFrame {
    pub(crate) protocol_version: u16,
    pub(crate) app_slug: String,
    pub(crate) instance_id: String,
    pub(crate) boot_id: [u8; 16],
    pub(crate) dial_slot: Option<u32>,
    pub(crate) conn_epoch: u64,
    pub(crate) capabilities: u64,
    pub(crate) timestamp_ms: u64,
    pub(crate) nonce: [u8; 16],
    pub(crate) mac: [u8; 32],
}

/// 全双工对称多路复用线缆帧（默认 `postcard` 二进制编码）。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum MeshFrame {
    Hello(HelloFrame),
    HelloReject {
        code: HelloRejectCode,
        reason: String,
    },
    Call {
        id: u64,
        method: String,
        payload: Vec<u8>,
        deadline_ms: u64,
        meta: Vec<(String, String)>,
    },
    Reply {
        id: u64,
        result: Result<Vec<u8>, RemoteError>,
    },
    Cancel {
        id: u64,
    },
    Notify {
        id: u64,
        topic: String,
        payload: Vec<u8>,
        ack: bool,
        meta: Vec<(String, String)>,
    },
    Ack {
        id: u64,
        err: Option<RemoteError>,
    },
    StreamOpen {
        id: u64,
        method: String,
        payload: Vec<u8>,
        initial_credits: u32,
        meta: Vec<(String, String)>,
    },
    StreamItem {
        id: u64,
        data: Vec<u8>,
    },
    StreamCredit {
        id: u64,
        credits: u32,
    },
    StreamClose {
        id: u64,
        err: Option<RemoteError>,
    },
    Ping {
        seq: u64,
    },
    Pong {
        seq: u64,
    },
    Drain,
}

/// 使用 `postcard` 编码帧并校验不超过 `max_frame_bytes`。
pub(crate) fn encode_frame(
    frame: &MeshFrame,
    max_frame_bytes: usize,
) -> Result<Vec<u8>, MeshError> {
    let bytes = postcard::to_stdvec(frame).map_err(|err| MeshError::Encode {
        message: err.to_string(),
    })?;
    if bytes.len() > max_frame_bytes {
        return Err(MeshError::FrameTooLarge {
            size: bytes.len(),
            limit: max_frame_bytes,
        });
    }
    Ok(bytes)
}

/// 统一的"帧能否发送"规则：序列化大小加封套预留不得超过 `max_frame_bytes`。
pub(crate) fn ensure_frame_fits(
    frame: &MeshFrame,
    max_frame_bytes: usize,
) -> Result<(), MeshError> {
    let raw = postcard::experimental::serialized_size(frame).map_err(|err| MeshError::Encode {
        message: err.to_string(),
    })?;
    let size = raw.saturating_add(ENVELOPE_RESERVE_BYTES);
    if size > max_frame_bytes {
        return Err(MeshError::FrameTooLarge {
            size,
            limit: max_frame_bytes,
        });
    }
    Ok(())
}

/// 校验帧长度后使用 `postcard` 解码帧。
pub(crate) fn decode_frame(bytes: &[u8], max_frame_bytes: usize) -> Result<MeshFrame, MeshError> {
    if bytes.len() > max_frame_bytes {
        return Err(MeshError::FrameTooLarge {
            size: bytes.len(),
            limit: max_frame_bytes,
        });
    }
    postcard::from_bytes(bytes).map_err(|err| MeshError::Protocol {
        message: format!("invalid mesh frame: {err}"),
    })
}

/// 序列化业务载荷为 `postcard` 字节。
pub(crate) fn encode_payload<T: Serialize>(value: &T) -> Result<Vec<u8>, MeshError> {
    postcard::to_stdvec(value).map_err(|err| MeshError::Encode {
        message: err.to_string(),
    })
}

/// 从 `postcard` 字节反序列化业务载荷。
pub(crate) fn decode_payload<T: serde::de::DeserializeOwned>(bytes: &[u8]) -> Result<T, MeshError> {
    postcard::from_bytes(bytes).map_err(|err| MeshError::Decode {
        message: err.to_string(),
    })
}
