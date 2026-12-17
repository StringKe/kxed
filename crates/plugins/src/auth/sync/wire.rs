//! 同步流的线缆格式：先发 postcard 编码的 JSON 总字节数，再按流单条上限切块发 JSON，最后正常关闭。
//! 快照与大型应用清单均可能远超单帧 64 KiB 上限，必须跨帧分片；先报总长以区分中途断流与正常结束。
//! 载荷使用 JSON 而非 postcard：`AttrValue` 为 `#[serde(untagged)]`，postcard 无法无损往返。

use super::{
    AppAuthzManifest, AuthzDeltaSnapshot, RegisterManifestAck, RoleTemplateManifest,
    MAX_MANIFEST_BYTES,
};
use crate::mesh::{MeshError, MeshStream, MeshStreamSender};
use kxed_core::auth::{AuthzError, SchemaFragment};
use serde::de::{DeserializeOwned, SeqAccess, Visitor};
use serde::{Deserialize, Deserializer, Serialize};
use std::fmt;

/// 与流式注册上线前旧版 `RoleTemplateManifest` 逐字段一致的 5 字段 postcard 线缆结构，用于滚动发布期新旧混跑。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct SingleFrameRoleTemplate {
    pub(super) role_key: String,
    #[serde(default)]
    pub(super) display_name: Option<String>,
    #[serde(default)]
    pub(super) actions: Vec<String>,
    #[serde(default)]
    pub(super) inherits: Vec<String>,
    #[serde(default)]
    pub(super) renamed_from: Option<String>,
}

/// 与旧版 `AppAuthzManifest` 逐字段一致的整帧 postcard 线缆结构，避免 positional 编码因新增字段解码失败。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct SingleFrameManifest {
    pub(super) app_slug: String,
    pub(super) build_version: String,
    pub(super) schema_fragment: SchemaFragment,
    pub(super) action_ids: Vec<String>,
    #[serde(default)]
    pub(super) display_name: Option<String>,
    #[serde(default)]
    pub(super) admin_url: Option<String>,
    #[serde(default)]
    pub(super) role_templates: Vec<SingleFrameRoleTemplate>,
}

impl From<&AppAuthzManifest> for SingleFrameManifest {
    fn from(manifest: &AppAuthzManifest) -> Self {
        Self {
            app_slug: manifest.app_slug.clone(),
            build_version: manifest.build_version.clone(),
            schema_fragment: manifest.schema_fragment.clone(),
            action_ids: manifest.action_ids.clone(),
            display_name: manifest.display_name.clone(),
            admin_url: manifest.admin_url.clone(),
            role_templates: manifest
                .role_templates
                .iter()
                .map(|tpl| SingleFrameRoleTemplate {
                    role_key: tpl.role_key.clone(),
                    display_name: tpl.display_name.clone(),
                    actions: tpl.actions.clone(),
                    inherits: tpl.inherits.clone(),
                    renamed_from: tpl.renamed_from.clone(),
                })
                .collect(),
        }
    }
}

impl From<SingleFrameManifest> for AppAuthzManifest {
    fn from(manifest: SingleFrameManifest) -> Self {
        Self {
            app_slug: manifest.app_slug,
            build_version: manifest.build_version,
            schema_fragment: manifest.schema_fragment,
            action_ids: manifest.action_ids,
            display_name: manifest.display_name,
            admin_url: manifest.admin_url,
            role_templates: manifest
                .role_templates
                .into_iter()
                .map(|tpl| RoleTemplateManifest {
                    role_key: tpl.role_key,
                    display_name: tpl.display_name,
                    actions: tpl.actions,
                    inherits: tpl.inherits,
                    renamed_from: tpl.renamed_from,
                    scope_type: None,
                    policy_template: None,
                })
                .collect(),
        }
    }
}

/// 与旧版整帧 `RegisterManifestAck` 兼容的回执线缆结构：序列化按 3 字段输出，反序列化兼容 2 字段与 3 字段旧 Hub。
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub(super) struct SingleFrameManifestAck {
    pub(super) accepted: bool,
    pub(super) revision: u64,
    pub(super) authority_id: Option<String>,
}

impl<'de> Deserialize<'de> for SingleFrameManifestAck {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        struct AckVisitor;
        impl<'de> Visitor<'de> for AckVisitor {
            type Value = SingleFrameManifestAck;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str(
                    "a legacy RegisterManifestAck tuple (accepted, revision[, authority_id])",
                )
            }

            fn visit_seq<A>(self, mut seq: A) -> Result<Self::Value, A::Error>
            where
                A: SeqAccess<'de>,
            {
                let accepted = seq
                    .next_element()?
                    .ok_or_else(|| serde::de::Error::invalid_length(0, &self))?;
                let revision = seq
                    .next_element()?
                    .ok_or_else(|| serde::de::Error::invalid_length(1, &self))?;
                // 兼容不带 authority_id 的更旧 Hub（2 字段 postcard 字节流到第 3 字段会 EOF）。
                let authority_id = seq
                    .next_element::<Option<String>>()
                    .ok()
                    .flatten()
                    .flatten();
                Ok(SingleFrameManifestAck {
                    accepted,
                    revision,
                    authority_id,
                })
            }
        }
        deserializer.deserialize_tuple(3, AckVisitor)
    }
}

impl From<SingleFrameManifestAck> for RegisterManifestAck {
    fn from(ack: SingleFrameManifestAck) -> Self {
        Self {
            accepted: ack.accepted,
            revision: ack.revision,
            authority_id: ack.authority_id,
            manifest_digest: None,
        }
    }
}

pub(super) enum StreamManifestError {
    /// 对端尚未注册流式清单处理器（滚动升级期间遇到旧 Hub），调用方可回落整帧兼容 RPC。
    MethodNotFound,
    Other(AuthzError),
}

fn is_method_not_found(err: &MeshError) -> bool {
    matches!(err, MeshError::MethodNotFound { .. })
        || matches!(err, MeshError::Remote { code, .. } if code == "mesh_method_not_found")
}

async fn send_json_chunks_on_sender<T: Serialize>(
    sender: &MeshStreamSender,
    payload: &T,
    close_after: bool,
    op: &str,
) -> Result<(), AuthzError> {
    let json = serde_json::to_vec(payload)
        .map_err(|err| AuthzError::Internal(format!("serialize {op} failed: {err}")))?;
    sender
        .send(&(json.len() as u64))
        .await
        .map_err(|err| sending_failed(op, err))?;
    for chunk in json.chunks(sender.max_item_bytes()) {
        sender
            .send_bytes(chunk.to_vec())
            .await
            .map_err(|err| sending_failed(op, err))?;
    }
    if close_after {
        sender.close().map_err(|err| sending_failed(op, err))?;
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
    send_json_chunks_on_sender(&stream.clone_sender(), snapshot, true, "delta").await
}

pub(super) async fn receive_snapshot(
    mut stream: MeshStream,
) -> Result<AuthzDeltaSnapshot, AuthzError> {
    receive_json_chunks(&mut stream, None, "pull delta").await
}

pub(super) async fn send_manifest_and_recv_ack(
    stream: MeshStream,
    manifest: &AppAuthzManifest,
) -> Result<RegisterManifestAck, StreamManifestError> {
    let (sender, mut receiver) = stream.split();
    let send_fut = send_json_chunks_on_sender(&sender, manifest, true, "register manifest");
    let recv_fut = receiver.recv::<RegisterManifestAck>();
    tokio::pin!(send_fut);
    tokio::pin!(recv_fut);

    // 并发等待发送完成与对端回执：若旧 Hub 立即回 StreamClose(mesh_method_not_found)，大清单无需卡在信用窗口即可立刻回落。
    let recv_res = tokio::select! {
        res = &mut recv_fut => res,
        send_res = &mut send_fut => {
            if let Err(send_err) = send_res {
                return Err(StreamManifestError::Other(send_err));
            }
            recv_fut.await
        }
    };
    match recv_res {
        Ok(Some(ack)) => Ok(ack),
        Ok(None) => Err(StreamManifestError::Other(AuthzError::Unavailable(
            "register manifest via mesh closed without hub acknowledgement".to_owned(),
        ))),
        Err(err) if is_method_not_found(&err) => Err(StreamManifestError::MethodNotFound),
        Err(err) => Err(StreamManifestError::Other(receiving_failed(
            "register manifest ack",
            err,
        ))),
    }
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
