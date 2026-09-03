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

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum LwOp {
    Render,
    Message,
    UploadAuth,
    UploadCommit,
    Fetch { stream: u64, index: u32 },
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
