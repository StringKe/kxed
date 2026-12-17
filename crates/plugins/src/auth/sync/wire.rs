//! 同步流的线缆格式：先发 postcard 编码的 JSON 总字节数，再按流单条上限切块发 JSON，最后正常关闭。
//! 快照与大型应用清单均可能远超单帧 64 KiB 上限，必须跨帧分片；先报总长以区分中途断流与正常结束。
//! 载荷使用 JSON 而非 postcard：`AttrValue` 为 `#[serde(untagged)]`，postcard 无法无损往返。

use super::{AppAuthzManifest, AuthzDeltaSnapshot, RegisterManifestAck, MAX_MANIFEST_BYTES};
use crate::mesh::{MeshError, MeshStream};
use kxed_core::auth::AuthzError;
use serde::de::DeserializeOwned;
use serde::Serialize;

async fn send_json_chunks<T: Serialize>(
    stream: &MeshStream,
    payload: &T,
    close_after: bool,
    op: &str,
) -> Result<(), AuthzError> {
    let json = serde_json::to_vec(payload)
        .map_err(|err| AuthzError::Internal(format!("serialize {op} failed: {err}")))?;
    stream
        .send(&(json.len() as u64))
        .await
        .map_err(|err| sending_failed(op, err))?;
    for chunk in json.chunks(stream.max_item_bytes()) {
        stream
            .send_bytes(chunk.to_vec())
            .await
            .map_err(|err| sending_failed(op, err))?;
    }
    if close_after {
        stream.close().map_err(|err| sending_failed(op, err))?;
    }
    Ok(())
}

async fn receive_json_chunks<T: DeserializeOwned>(
    stream: &mut MeshStream,
    max_bytes: Option<usize>,
    op: &str,
) -> Result<T, AuthzError> {
    let expected = stream
        .recv::<u64>()
        .await
        .map_err(|err| receiving_failed(op, err))?
        .ok_or_else(|| {
            AuthzError::Unavailable(format!("{op} via mesh closed before its length"))
        })?;
    if let Some(limit) = max_bytes {
        if expected > limit as u64 {
            return Err(AuthzError::Unavailable(format!(
                "{op} payload size {expected} bytes exceeds limit {limit} bytes"
            )));
        }
    }
    let mut json = Vec::new();
    while let Some(chunk) = stream
        .recv_bytes()
        .await
        .map_err(|err| receiving_failed(op, err))?
    {
        json.extend_from_slice(&chunk);
        if json.len() as u64 > expected {
            return Err(mismatched(op, json.len(), expected));
        }
    }
    if json.len() as u64 != expected {
        return Err(mismatched(op, json.len(), expected));
    }
    serde_json::from_slice(&json)
        .map_err(|err| AuthzError::Internal(format!("deserialize {op} failed: {err}")))
}

pub(super) async fn send_snapshot(
    stream: &MeshStream,
    snapshot: &AuthzDeltaSnapshot,
) -> Result<(), AuthzError> {
    send_json_chunks(stream, snapshot, true, "delta").await
}

pub(super) async fn receive_snapshot(
    mut stream: MeshStream,
) -> Result<AuthzDeltaSnapshot, AuthzError> {
    receive_json_chunks(&mut stream, None, "pull delta").await
}

pub(super) async fn send_manifest_and_recv_ack(
    mut stream: MeshStream,
    manifest: &AppAuthzManifest,
) -> Result<RegisterManifestAck, AuthzError> {
    send_json_chunks(&stream, manifest, true, "register manifest").await?;
    stream
        .recv::<RegisterManifestAck>()
        .await
        .map_err(|err| receiving_failed("register manifest ack", err))?
        .ok_or_else(|| {
            AuthzError::Unavailable(
                "register manifest via mesh closed without hub acknowledgement".to_owned(),
            )
        })
}

pub(super) async fn receive_manifest(
    stream: &mut MeshStream,
) -> Result<AppAuthzManifest, AuthzError> {
    receive_json_chunks(stream, Some(MAX_MANIFEST_BYTES), "register manifest").await
}

pub(super) async fn send_manifest_ack(
    stream: &MeshStream,
    ack: &RegisterManifestAck,
) -> Result<(), AuthzError> {
    stream
        .send(ack)
        .await
        .map_err(|err| sending_failed("register manifest ack", err))?;
    stream
        .close()
        .map_err(|err| sending_failed("register manifest ack", err))
}

fn sending_failed(op: &str, err: MeshError) -> AuthzError {
    AuthzError::Unavailable(format!("stream {op} via mesh failed: {err}"))
}

fn receiving_failed(op: &str, err: MeshError) -> AuthzError {
    AuthzError::Unavailable(format!("{op} via mesh failed: {err}"))
}

fn mismatched(op: &str, received: usize, expected: u64) -> AuthzError {
    AuthzError::Unavailable(format!(
        "{op} via mesh received {received} bytes, expected {expected}"
    ))
}
