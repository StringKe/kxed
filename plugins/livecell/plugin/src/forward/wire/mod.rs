//! 会话 kind 的分段帧形状：路由头走 header 段，全部变长字段进 payload。

mod body;
mod codec;
#[cfg(test)]
mod tests;

pub(crate) use body::{
    command_error_body, entropy_epoch, expired_response_body, gone_response_body, lagged_push_body,
    unavailable_response_body, upload_gone_body,
};
pub(crate) use codec::{assets_from_descriptors, effect_from_value, effect_to_value};

use crate::mesh::MAX_MESH_HEADER;
use bytes::Bytes;
use kxed_livecell::Viewer;
use serde::{Deserialize, Serialize};

/// owner 产出的 WebSocket chunk frame 由接入节点原样转给浏览器，frame 编码随版本走，
/// 新旧节点混跑时按版本拒绝，避免浏览器收到自己不认识的编码。
pub(crate) const LC_VERSION: u16 = 6;
pub(crate) const LC_INLINE_BYTES: usize = 60 * 1024;
pub(crate) const LC_VIEWER_FIELD_BYTES: usize = 512;
pub(crate) const LC_CHUNK_BYTES: usize = LC_INLINE_BYTES;
pub(crate) const LC_HEADER_MAX: usize = MAX_MESH_HEADER;
/// 单条 stream 的分块上限：对端 stage 预算的配置上限是 512 MiB，按 LC_CHUNK_BYTES
/// 切分至多产生这么多块；更大的计数只可能来自畸形或敌意的 reply 头，分配前必须挡住。
pub(crate) const LC_MAX_STREAM_CHUNKS: u32 = (512 * 1024 * 1024 / LC_CHUNK_BYTES) as u32 + 1;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum LcOp {
    Render,
    Message,
    /// WS 代理握手：payload 是浏览器首帧的原始字节，owner 侧据此建 attachment。
    Connect,
    /// WS 代理收尾：owner 侧解除 attachment 并归还连接计数。
    Detach,
    UploadAuth,
    UploadCommit,
    /// 接入节点在 commit 之前放弃上传：owner 立即归还票据名额，不等 TTL。
    UploadRelease,
    /// session 转交：owner 侧执行 engine notification_action 并回传产生的 Effect。
    NotificationAction,
    /// 服务端主动路径的集群扇出：payload 是 LcRelay，接收侧调本地投递，一跳封顶。
    Relay,
    Fetch {
        stream: u64,
        index: u32,
    },
}

#[derive(Clone, Serialize, Deserialize)]
pub(crate) struct LcHeader {
    pub version: u16,
    pub epoch: [u8; 8],
    pub op: LcOp,
    pub channel: u64,
    pub guard: Option<String>,
    pub subject: Option<String>,
    pub tenant: Option<String>,
    pub auth_session: Option<String>,
}

impl LcHeader {
    fn viewer_fields(&self) -> impl Iterator<Item = &str> {
        [
            self.guard.as_deref(),
            self.subject.as_deref(),
            self.tenant.as_deref(),
            self.auth_session.as_deref(),
        ]
        .into_iter()
        .flatten()
    }

    pub(crate) fn encode(&self) -> Result<Bytes, ForwardWireError> {
        if self
            .viewer_fields()
            .any(|field| field.len() > LC_VIEWER_FIELD_BYTES)
        {
            return Err(ForwardWireError::HeaderTooLarge);
        }
        let bytes = serde_json::to_vec(self).map_err(|_| ForwardWireError::HeaderTooLarge)?;
        if bytes.len() > LC_HEADER_MAX {
            return Err(ForwardWireError::HeaderTooLarge);
        }
        Ok(Bytes::from(bytes))
    }

    pub(crate) fn decode(bytes: &[u8]) -> Result<Self, ForwardWireError> {
        if bytes.len() > LC_HEADER_MAX {
            return Err(ForwardWireError::HeaderTooLarge);
        }
        #[derive(Deserialize)]
        struct Version {
            version: u16,
        }
        // 先只读版本：旧节点的头可能缺新字段，整体解码失败会被误归为畸形。
        let version = serde_json::from_slice::<Version>(bytes)
            .map_err(|_| ForwardWireError::Malformed)?
            .version;
        if version != LC_VERSION {
            return Err(ForwardWireError::VersionMismatch);
        }
        let header: Self =
            serde_json::from_slice(bytes).map_err(|_| ForwardWireError::Malformed)?;
        if header
            .viewer_fields()
            .any(|field| field.len() > LC_VIEWER_FIELD_BYTES)
        {
            return Err(ForwardWireError::HeaderTooLarge);
        }
        Ok(header)
    }

    pub(crate) fn from_viewer(epoch: [u8; 8], op: LcOp, viewer: &Viewer) -> Self {
        Self {
            version: LC_VERSION,
            epoch,
            op,
            channel: 0,
            guard: viewer.guard().map(str::to_string),
            subject: viewer.subject().map(str::to_string),
            tenant: viewer.tenant().map(str::to_string),
            auth_session: viewer.auth_session().map(str::to_string),
        }
    }

    pub(crate) fn viewer(&self) -> Viewer {
        let mut viewer = match &self.subject {
            Some(subject) => {
                let mut viewer = Viewer::authenticated(subject.clone());
                if let Some(session) = &self.auth_session {
                    viewer = viewer.with_auth_session(session.clone());
                }
                match &self.tenant {
                    Some(tenant) => viewer.with_tenant(tenant.clone()),
                    None => viewer,
                }
            }
            None => Viewer::anonymous(),
        };
        if let Some(guard) = &self.guard {
            viewer = viewer.with_guard(guard.clone());
        }
        viewer
    }
}

impl std::fmt::Debug for LcHeader {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("LcHeader")
            .field("version", &self.version)
            .field("epoch", &self.epoch)
            .field("op", &self.op)
            .field("channel", &self.channel)
            .field("guard", &self.guard)
            .field("subject", &self.subject)
            .field("tenant", &self.tenant)
            .field(
                "auth_session",
                &self.auth_session.as_ref().map(|_| "[REDACTED]"),
            )
            .finish()
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct LcRender {
    pub path: String,
    pub query: Option<String>,
    pub session: Option<String>,
    /// 接入节点协商出的语言：请求头只在接入节点，owner 据此 mount 并写 `<html lang>`。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub locale: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct LcMessage {
    pub session: Option<String>,
    pub body: Box<serde_json::value::RawValue>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub locale: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct LcUploadCredentials {
    pub page: String,
    pub connection: String,
    pub csrf: String,
    pub revision: u64,
    pub field: String,
    pub name: String,
    pub content_type: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct LcUploadAuth {
    pub credentials: LcUploadCredentials,
    pub size: usize,
    /// 接入节点生成的票据键：没收到票据号的接入节点也能按它归还。
    pub nonce: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct LcUploadCommit {
    pub ticket: u64,
    pub uploaded: kxed_livecell::UploadedFile,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct LcUploadRelease {
    pub nonce: String,
}

impl From<&kxed_livecell::UploadCredentials> for LcUploadCredentials {
    fn from(credentials: &kxed_livecell::UploadCredentials) -> Self {
        Self {
            page: credentials.page.clone(),
            connection: credentials.connection.clone(),
            csrf: credentials.csrf.clone(),
            revision: credentials.revision,
            field: credentials.field.clone(),
            name: credentials.name.clone(),
            content_type: credentials.content_type.clone(),
        }
    }
}

/// owner 的回答。Missing/Draining/Busy 是接入节点必须特殊处置的三个信号，
/// 其余 owner 侧结论一律 Inline 携带最终 HTTP 状态与响应体。
#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) enum LcReply {
    Inline {
        http_status: u16,
        session: Option<String>,
    },
    Stream {
        http_status: u16,
        session: Option<String>,
        stream: u64,
        chunks: u32,
        bytes: u32,
    },
    Missing,
    Draining,
    Busy,
}

impl LcReply {
    pub(crate) fn encode(&self) -> Result<Bytes, ForwardWireError> {
        serde_json::to_vec(self)
            .map(Bytes::from)
            .map_err(|_| ForwardWireError::ReplyTooLarge)
    }

    pub(crate) fn decode(bytes: &[u8]) -> Result<Self, ForwardWireError> {
        serde_json::from_slice(bytes).map_err(|_| ForwardWireError::ReplyTooLarge)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ForwardWireError {
    HeaderTooLarge,
    /// 对端的 `LC_VERSION` 与本节点不同：新旧节点混跑，不是载荷问题。
    VersionMismatch,
    /// header 段不是本版本的 LcHeader JSON。
    Malformed,
    ReplyTooLarge,
    Payload,
}

/// Relay 扇出目标。Topic 与 engine 的 RelayTarget::Topic 对应，All 达全部 live page。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum LcRelayTarget {
    Topic(String),
    All,
}

/// 扇出单位是 effect 连同 assets 的描述符：接收侧按描述符重建资产注册，
/// 只传 effect 会让接收节点的 ServerMessage.assets 为空、morph 进无样式 DOM。
#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct LcRelayDelivery {
    pub effect: serde_json::Value,
    pub assets: Vec<kxed_livecell::AssetDescriptor>,
}

/// `seq` 是发送侧按 target 递增的帧序号：relay 是尽力而为的 tell，接收侧靠序号
/// 缺口发现丢帧并补一条 livecell:realtime-lagged，旧节点缺该字段时回落 0。
#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct LcRelay {
    pub target: LcRelayTarget,
    pub delivery: LcRelayDelivery,
    #[serde(default)]
    pub seq: u64,
}

/// Relay tell 的载荷形态：小载荷直接内联完整 LcRelay 对象；超过 LC_INLINE_BYTES
/// 时发送侧把 LcRelay 的序列化字节暂存进自己的 StreamStage，接收侧按 stream 头
/// 用 Fetch ask 拉回重组（与 reply 溢出共用同一条拉取路径）。
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum LcRelayBody {
    Inline(LcRelay),
    Stream {
        stream: u64,
        chunks: u32,
    },
    /// 不是扇出：重挂成功的节点用它作废别处可能仍然活着的同名 page，
    /// 封住 Gone 误判把一个逻辑会话分叉成两份页面的窗口。page token 不是凭证，
    /// 接收侧只摘除属于 `session`（发起重挂的浏览器 cookie）的 page。
    Retire {
        page: String,
        session: String,
    },
    /// `LivecellRuntime::publish` 的扇出：只带消息，接收节点按各自 page 的 viewer 执行 `info` 并渲染。
    /// 旧节点不认识这个变体，按畸形帧丢弃，混跑期间对端页面收不到这条消息。
    Publish(kxed_livecell::TopicMessage),
    /// `LivecellRuntime::notify_viewer` 的扇出：收件人只带 guard 与 subject，接收节点按这两项写自己持有的会话；旧节点同样按畸形帧丢弃。
    Notify(LcNotify),
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct LcNotify {
    pub guard: Option<String>,
    pub subject: String,
    pub level: String,
    pub message: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct LcNotificationAction {
    pub session: String,
    pub page: String,
    pub id: String,
    pub close: bool,
}

impl LcRelay {
    pub(crate) fn encode(&self) -> Result<Vec<u8>, ForwardWireError> {
        serde_json::to_vec(self).map_err(|_| ForwardWireError::Payload)
    }

    pub(crate) fn decode(bytes: &[u8]) -> Result<Self, ForwardWireError> {
        serde_json::from_slice(bytes).map_err(|_| ForwardWireError::Payload)
    }
}
