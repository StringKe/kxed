//! `pull_delta` 流的线缆格式：先发一条 postcard 编码的 JSON 总字节数，再按流的单条上限切块发 JSON，最后正常关闭。
//! 快照可能远超单帧上限，必须跨帧；先报总长，接收方才能把中途断流与正常结束区分开，半份快照不会被应用。
//! 载荷用 JSON 而不是 postcard：`AttrValue` 是 `#[serde(untagged)]`，postcard 无法往返。

use super::AuthzDeltaSnapshot;
use crate::mesh::{MeshError, MeshStream};
use kxed_core::auth::AuthzError;

pub(super) async fn send_snapshot(
    stream: &MeshStream,
    snapshot: &AuthzDeltaSnapshot,
) -> Result<(), AuthzError> {
    let json = serde_json::to_vec(snapshot)
        .map_err(|err| AuthzError::Internal(format!("serialize delta failed: {err}")))?;
    stream
        .send(&(json.len() as u64))
        .await
        .map_err(sending_failed)?;
    for chunk in json.chunks(stream.max_item_bytes()) {
        stream
            .send_bytes(chunk.to_vec())
            .await
            .map_err(sending_failed)?;
    }
    stream.close().map_err(sending_failed)
}

pub(super) async fn receive_snapshot(
    mut stream: MeshStream,
) -> Result<AuthzDeltaSnapshot, AuthzError> {
    let expected = stream
        .recv::<u64>()
        .await
        .map_err(receiving_failed)?
        .ok_or_else(|| {
            AuthzError::Unavailable("pull delta via mesh closed before its length".to_owned())
        })?;
    let mut json = Vec::new();
    while let Some(chunk) = stream.recv_bytes().await.map_err(receiving_failed)? {
        json.extend_from_slice(&chunk);
        if json.len() as u64 > expected {
            return Err(mismatched(json.len(), expected));
        }
    }
    if json.len() as u64 != expected {
        return Err(mismatched(json.len(), expected));
    }
    serde_json::from_slice(&json)
        .map_err(|err| AuthzError::Internal(format!("deserialize delta failed: {err}")))
}

fn sending_failed(err: MeshError) -> AuthzError {
    AuthzError::Unavailable(format!("stream delta via mesh failed: {err}"))
}

fn receiving_failed(err: MeshError) -> AuthzError {
    AuthzError::Unavailable(format!("pull delta via mesh failed: {err}"))
}

fn mismatched(received: usize, expected: u64) -> AuthzError {
    AuthzError::Unavailable(format!(
        "pull delta via mesh received {received} bytes, expected {expected}"
    ))
}
