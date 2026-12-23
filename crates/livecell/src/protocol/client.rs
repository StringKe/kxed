use super::limits::{
    DEFAULT_MAX_OPERATIONS, MAX_CLIENT_MESSAGE_BYTES, MAX_GUARD_BYTES, MAX_REMOUNT_TARGET_BYTES,
    PROTOCOL_VERSION,
};
use super::ProtocolError;
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct ClientMessage {
    pub version: u16,
    pub connection: String,
    pub page: String,
    /// 页面所属 guard，回显首屏的 `data-livecell-guard`；宿主据此选取同一 guard 的身份。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub guard: Option<String>,
    pub csrf: String,
    pub revision: u64,
    pub event_id: String,
    pub kind: ClientKind,
    pub target: String,
    #[serde(default)]
    pub payload: Value,
    #[serde(default)]
    pub updates: Vec<ComponentUpdate>,
    #[serde(default)]
    pub calls: Vec<ComponentCall>,
    /// 浏览器端 `kxed-view-patcher` 已应用的最新增量 Patch 序号（仅 `Connect` 握手可选携带，用于断线重连增量补发或 `FullSync` 回退）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_applied_seq: Option<u32>,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct ComponentUpdate {
    pub path: String,
    pub value: Value,
    /// 长字段的一片，`value` 是这一片的文本。声明了 `data-livecell-parts` 的字段才接受分片。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub part: Option<UpdatePart>,
}

/// 同一路径按 `index` 从 0 连续发送，每片独占一条消息，发到 `count - 1` 时服务端拼接写入。
#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct UpdatePart {
    pub index: u32,
    pub count: u32,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct ComponentCall {
    pub method: String,
    #[serde(default)]
    pub params: Vec<Value>,
    #[serde(default)]
    pub metadata: Value,
}

impl ClientMessage {
    pub fn decode(bytes: &[u8]) -> Result<Self, ProtocolError> {
        Self::decode_with_limits(bytes, MAX_CLIENT_MESSAGE_BYTES, DEFAULT_MAX_OPERATIONS)
    }

    pub fn decode_with_limits(
        bytes: &[u8],
        max_bytes: usize,
        max_operations: usize,
    ) -> Result<Self, ProtocolError> {
        DecodedMessage::decode(bytes, max_bytes, max_operations).map(DecodedMessage::into_message)
    }

    pub fn validate(&self) -> Result<(), ProtocolError> {
        self.validate_with_limits(MAX_CLIENT_MESSAGE_BYTES, DEFAULT_MAX_OPERATIONS)
    }

    pub fn validate_with_limits(
        &self,
        max_bytes: usize,
        max_operations: usize,
    ) -> Result<(), ProtocolError> {
        self.checked_len(max_bytes, max_operations).map(drop)
    }

    fn checked_len(&self, max_bytes: usize, max_operations: usize) -> Result<usize, ProtocolError> {
        self.validate_fields(max_operations)?;
        let encoded = crate::store::try_json_len(self).map_err(ProtocolError::InvalidJson)?;
        if encoded > max_bytes {
            return Err(ProtocolError::MessageTooLarge { limit: max_bytes });
        }
        Ok(encoded)
    }

    fn validate_fields(&self, max_operations: usize) -> Result<(), ProtocolError> {
        if self.version != PROTOCOL_VERSION {
            return Err(ProtocolError::UnsupportedVersion(self.version));
        }
        for (field, value) in [
            ("connection", self.connection.as_str()),
            ("page", self.page.as_str()),
            ("csrf", self.csrf.as_str()),
            ("event_id", self.event_id.as_str()),
        ] {
            if value.is_empty() {
                return Err(ProtocolError::EmptyField(field));
            }
            if value.len() > 256 {
                return Err(ProtocolError::FieldTooLong(field));
            }
        }
        if let Some(guard) = &self.guard {
            if guard.is_empty() {
                return Err(ProtocolError::EmptyField("guard"));
            }
            if guard.len() > MAX_GUARD_BYTES {
                return Err(ProtocolError::FieldTooLong("guard"));
            }
        }
        if self.target.is_empty() {
            return Err(ProtocolError::EmptyField("target"));
        }
        // remount 与 navigate 的 target 是完整 URL，256 字节装不下带筛选、搜索词与分页游标的列表页；其余 kind 的 target 是组件内名字，上限 256 字节。
        let target_limit = match self.kind {
            ClientKind::Remount | ClientKind::Navigate => MAX_REMOUNT_TARGET_BYTES,
            _ => 256,
        };
        if self.target.len() > target_limit {
            return Err(ProtocolError::FieldTooLong("target"));
        }
        if self.updates.len() + self.calls.len() > max_operations {
            return Err(ProtocolError::TooManyOperations {
                limit: max_operations,
            });
        }
        match self.kind {
            ClientKind::Event if self.updates.is_empty() && self.calls.is_empty() => {
                return Err(ProtocolError::MissingOperations);
            }
            ClientKind::Query if self.calls.is_empty() => {
                return Err(ProtocolError::MissingOperations);
            }
            ClientKind::Query if !self.updates.is_empty() => {
                return Err(ProtocolError::InvalidOperations);
            }
            ClientKind::Remount if !self.calls.is_empty() => {
                return Err(ProtocolError::InvalidOperations);
            }
            ClientKind::Remount => {
                // 重挂只允许回放 field: 表单态；版本封条只能验证基线，不能执行写入动作。
                for update in &self.updates {
                    if !update.path.starts_with("field:") {
                        return Err(ProtocolError::InvalidOperations);
                    }
                }
            }
            ClientKind::Connect | ClientKind::Navigate | ClientKind::Drop
                if !self.updates.is_empty() || !self.calls.is_empty() =>
            {
                return Err(ProtocolError::InvalidOperations);
            }
            _ => {}
        }
        for update in &self.updates {
            validate_operation_name("update path", &update.path)?;
            if let Some(part) = update.part {
                let alone = self.updates.len() == 1 && self.calls.is_empty();
                if self.kind != ClientKind::Event
                    || !alone
                    || part.index >= part.count
                    || !update.value.is_string()
                {
                    return Err(ProtocolError::InvalidOperations);
                }
            }
        }
        for call in &self.calls {
            validate_operation_name("call method", &call.method)?;
        }
        Ok(())
    }
}

/// 已按 runtime 限额校验过的命令，只能经 `LivecellRuntime::decode_command` 或 `check_command` 得到。
/// `bytes` 是解码时的原始长度（自行构造时为 JSON 长度），命令路径的限额与去重计长共用它，避免重复校验与序列化。
#[derive(Clone, Debug, PartialEq)]
pub struct DecodedMessage {
    message: ClientMessage,
    bytes: usize,
}

impl DecodedMessage {
    pub(crate) fn decode(
        bytes: &[u8],
        max_bytes: usize,
        max_operations: usize,
    ) -> Result<Self, ProtocolError> {
        if bytes.len() > max_bytes {
            return Err(ProtocolError::MessageTooLarge { limit: max_bytes });
        }
        let message: ClientMessage =
            serde_json::from_slice(bytes).map_err(ProtocolError::InvalidJson)?;
        message.validate_fields(max_operations)?;
        Ok(Self {
            message,
            bytes: bytes.len(),
        })
    }

    pub(crate) fn check(
        message: ClientMessage,
        max_bytes: usize,
        max_operations: usize,
    ) -> Result<Self, ProtocolError> {
        let bytes = message.checked_len(max_bytes, max_operations)?;
        Ok(Self { message, bytes })
    }

    pub fn bytes(&self) -> usize {
        self.bytes
    }

    pub fn into_message(self) -> ClientMessage {
        self.message
    }
}

impl std::ops::Deref for DecodedMessage {
    type Target = ClientMessage;

    fn deref(&self) -> &ClientMessage {
        &self.message
    }
}

fn validate_operation_name(field: &'static str, value: &str) -> Result<(), ProtocolError> {
    if value.is_empty() {
        return Err(ProtocolError::EmptyField(field));
    }
    if value.len() > 256 {
        return Err(ProtocolError::FieldTooLong(field));
    }
    Ok(())
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum ClientKind {
    Connect,
    Event,
    Query,
    Navigate,
    Drop,
    /// 携带服务端渲染的表单态快照，在全新 incarnation 上重建 page。
    Remount,
}
