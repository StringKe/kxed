//! KIND_LIVEWIRE 的 segmented 帧形状：路由头走 metadata，全部变长字段进 payload。

use bytes::Bytes;
use kxed_fabric::MAX_METADATA;
use kxed_livewire::Viewer;
use serde::{Deserialize, Serialize};

pub(crate) const LW_VERSION: u16 = 1;
pub(crate) const LW_INLINE_BYTES: usize = 60 * 1024;
pub(crate) const LW_VIEWER_FIELD_BYTES: usize = 512;
pub(crate) const LW_CHUNK_BYTES: usize = LW_INLINE_BYTES;
pub(crate) const LW_HEADER_MAX: usize = MAX_METADATA;
/// 单条 stream 的分块上限：对端 stage 预算的配置上限是 512 MiB，按 LW_CHUNK_BYTES
/// 切分至多产生这么多块；更大的计数只可能来自畸形或敌意的 reply 头，分配前必须挡住。
pub(crate) const LW_MAX_STREAM_CHUNKS: u32 = (512 * 1024 * 1024 / LW_CHUNK_BYTES) as u32 + 1;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum LwOp {
    Render,
    Message,
    /// WS 代理握手：payload 是浏览器首帧的原始字节，owner 侧据此建 attachment。
    Connect,
    /// WS 代理收尾：owner 侧解除 attachment 并归还连接计数。
    Detach,
    UploadAuth,
    UploadCommit,
    /// session 扇出：owner 侧执行 engine notify 并回传生成的 Notification。
    Notify,
    /// session 扇出：owner 侧执行 engine notification_action 并回传产生的 Effect。
    NotificationAction,
    /// 服务端主动路径的集群扇出：payload 是 LwRelay，接收侧调本地投递，一跳封顶。
    Relay,
    Fetch {
        stream: u64,
        index: u32,
    },
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct LwHeader {
    pub version: u16,
    pub epoch: [u8; 8],
    pub op: LwOp,
    pub channel: u64,
    pub subject: Option<String>,
    pub tenant: Option<String>,
}

impl LwHeader {
    pub(crate) fn encode(&self) -> Result<Bytes, ForwardWireError> {
        for field in [self.subject.as_deref(), self.tenant.as_deref()]
            .into_iter()
            .flatten()
        {
            if field.len() > LW_VIEWER_FIELD_BYTES {
                return Err(ForwardWireError::HeaderTooLarge);
            }
        }
        let bytes = serde_json::to_vec(self).map_err(|_| ForwardWireError::HeaderTooLarge)?;
        if bytes.len() > LW_HEADER_MAX {
            return Err(ForwardWireError::HeaderTooLarge);
        }
        Ok(Bytes::from(bytes))
    }

    pub(crate) fn decode(bytes: &[u8]) -> Result<Self, ForwardWireError> {
        if bytes.len() > LW_HEADER_MAX {
            return Err(ForwardWireError::HeaderTooLarge);
        }
        let header: Self =
            serde_json::from_slice(bytes).map_err(|_| ForwardWireError::HeaderTooLarge)?;
        if header.version != LW_VERSION {
            return Err(ForwardWireError::HeaderTooLarge);
        }
        Ok(header)
    }

    pub(crate) fn from_viewer(epoch: [u8; 8], op: LwOp, viewer: &Viewer) -> Self {
        Self {
            version: LW_VERSION,
            epoch,
            op,
            channel: 0,
            subject: viewer.subject().map(str::to_string),
            tenant: viewer.tenant().map(str::to_string),
        }
    }

    pub(crate) fn viewer(&self) -> Viewer {
        match &self.subject {
            Some(subject) => {
                let viewer = Viewer::authenticated(subject.clone());
                match &self.tenant {
                    Some(tenant) => viewer.with_tenant(tenant.clone()),
                    None => viewer,
                }
            }
            None => Viewer::anonymous(),
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct LwRender {
    pub path: String,
    pub query: Option<String>,
    pub session: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct LwMessage {
    pub session: Option<String>,
    pub body: Box<serde_json::value::RawValue>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct LwUploadCredentials {
    pub page: String,
    pub connection: String,
    pub csrf: String,
    pub revision: u64,
    pub field: String,
    pub name: String,
    pub content_type: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct LwUploadAuth {
    pub credentials: LwUploadCredentials,
    pub size: usize,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct LwUploadCommit {
    pub ticket: u64,
    pub uploaded: kxed_livewire::UploadedFile,
}

impl From<&kxed_livewire::UploadCredentials> for LwUploadCredentials {
    fn from(credentials: &kxed_livewire::UploadCredentials) -> Self {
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
pub(crate) enum LwReply {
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

impl LwReply {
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
    ReplyTooLarge,
    Payload,
}

/// Relay 扇出目标。Topic 与 engine 的 RelayTarget::Topic 对应，All 达全部 live page。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum LwRelayTarget {
    Topic(String),
    All,
}

/// 扇出单位是 effect 连同 assets 的描述符：接收侧按描述符重建资产注册，
/// 只传 effect 会让接收节点的 ServerMessage.assets 为空、morph 进无样式 DOM。
#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct LwRelayDelivery {
    pub effect: serde_json::Value,
    pub assets: Vec<kxed_livewire::AssetDescriptor>,
}

/// `seq` 是发送侧按 target 递增的帧序号：relay 是尽力而为的 tell，接收侧靠序号
/// 缺口发现丢帧并补一条 livewire:realtime-lagged，旧节点缺该字段时回落 0。
#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct LwRelay {
    pub target: LwRelayTarget,
    pub delivery: LwRelayDelivery,
    #[serde(default)]
    pub seq: u64,
}

/// Relay tell 的载荷形态：小载荷直接内联完整 LwRelay 对象；超过 LW_INLINE_BYTES
/// 时发送侧把 LwRelay 的序列化字节暂存进自己的 StreamStage，接收侧按 stream 头
/// 用 Fetch ask 拉回重组（与 reply 溢出共用同一条拉取路径）。
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum LwRelayBody {
    Inline(LwRelay),
    Stream {
        stream: u64,
        chunks: u32,
    },
    /// 不是扇出：重挂成功的节点用它作废别处可能仍然活着的同名 page，
    /// 封住 Gone 误判把一个逻辑会话分叉成两份页面的窗口。
    Retire {
        page: String,
    },
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct LwNotify {
    pub session: String,
    pub level: String,
    pub message: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct LwNotificationAction {
    pub session: String,
    pub page: String,
    pub id: String,
    pub close: bool,
}

impl LwRelay {
    pub(crate) fn encode(&self) -> Result<Vec<u8>, ForwardWireError> {
        serde_json::to_vec(self).map_err(|_| ForwardWireError::Payload)
    }

    pub(crate) fn decode(bytes: &[u8]) -> Result<Self, ForwardWireError> {
        serde_json::from_slice(bytes).map_err(|_| ForwardWireError::Payload)
    }
}
