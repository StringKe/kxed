use super::limits::MAX_BROWSER_EFFECT_KIND_BYTES;
use super::{ProtocolError, StreamAt};
use serde::ser::SerializeMap;
use serde::{Deserialize, Serialize, Serializer};
use serde_json::Value;

#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct ServerMessage {
    pub version: u16,
    pub page: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub connection: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub csrf: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub event_id: Option<String>,
    pub revision: u64,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub returns: Vec<Value>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub dispatches: Vec<Dispatch>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<crate::CommandError>,
    pub assets: Vec<crate::AssetDescriptor>,
    pub effects: Vec<Effect>,
}

#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct Dispatch {
    pub name: String,
    pub params: Vec<Value>,
    #[serde(rename = "self")]
    pub self_only: bool,
}

#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum Effect {
    Morph {
        target: String,
        html: String,
    },
    /// `kxed-view` 增量 DOM Patch 帧（由 `BlockSnapshot` Diff 或细粒度响应式产出）。
    Patch {
        target: String,
        frame: kxed_view::JsonPatchFrame,
    },
    Redirect {
        url: String,
    },
    Navigate {
        url: String,
    },
    Validation {
        errors: Value,
    },
    Event {
        name: String,
        payload: Value,
    },
    /// 宿主 incarnation 已消失，浏览器必须带表单态原地重挂。reason 只用于观测，浏览器不按 reason 分支；该变体由框架合成，业务入口全部被拒绝。
    Remount {
        reason: RemountReason,
    },
    Custom {
        kind: String,
        payload: Value,
    },
    /// 把 html 接到 `lc-{target}` 元素末尾，不替换已有内容；`EventCtx::append_html` 在事件中途送出它。
    Append {
        target: String,
        html: String,
    },
    /// 在 `data-kxed-stream="{name}"` 容器里按 key 插入一项；同 key 已存在时原位替换。
    StreamInsert {
        name: String,
        key: String,
        html: String,
        at: StreamAt,
    },
    StreamDelete {
        name: String,
        key: String,
    },
}

/// 框架 effect 的 wire kind，`Effect::custom` 不能占用。
pub(crate) const RESERVED_EFFECT_KINDS: [&str; 10] = [
    "morph",
    "patch",
    "redirect",
    "navigate",
    "validation",
    "event",
    "remount",
    "append",
    "stream_insert",
    "stream_delete",
];

/// 触发重挂的宿主侧证据。Gone 表示 owner incarnation 确认消失，Unavailable 表示宿主暂时无法继续服务当前 page（drain、远端附件失效等）。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum RemountReason {
    Gone,
    Unavailable,
}

impl Effect {
    pub fn custom(kind: impl Into<String>, payload: Value) -> Result<Self, ProtocolError> {
        let kind = kind.into();
        if kind.is_empty() || kind.len() > MAX_BROWSER_EFFECT_KIND_BYTES {
            return Err(ProtocolError::InvalidEffectKind);
        }
        if RESERVED_EFFECT_KINDS.contains(&kind.as_str()) {
            return Err(ProtocolError::ReservedEffectKind);
        }
        Ok(Self::Custom { kind, payload })
    }
}

impl Serialize for Effect {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        let fields = match self {
            Self::StreamInsert { at, .. } => 5 + usize::from(at.max_items().is_some()),
            Self::Morph { .. }
            | Self::Patch { .. }
            | Self::Event { .. }
            | Self::Append { .. }
            | Self::StreamDelete { .. } => 3,
            Self::Redirect { .. }
            | Self::Navigate { .. }
            | Self::Validation { .. }
            | Self::Remount { .. }
            | Self::Custom { .. } => 2,
        };
        let mut map = serializer.serialize_map(Some(fields))?;
        match self {
            Self::Morph { target, html } => {
                map.serialize_entry("kind", "morph")?;
                map.serialize_entry("target", target)?;
                map.serialize_entry("html", html)?;
            }
            Self::Patch { target, frame } => {
                map.serialize_entry("kind", "patch")?;
                map.serialize_entry("target", target)?;
                map.serialize_entry("frame", frame)?;
            }
            Self::Redirect { url } => {
                map.serialize_entry("kind", "redirect")?;
                map.serialize_entry("url", url)?;
            }
            Self::Navigate { url } => {
                map.serialize_entry("kind", "navigate")?;
                map.serialize_entry("url", url)?;
            }
            Self::Validation { errors } => {
                map.serialize_entry("kind", "validation")?;
                map.serialize_entry("errors", errors)?;
            }
            Self::Event { name, payload } => {
                map.serialize_entry("kind", "event")?;
                map.serialize_entry("name", name)?;
                map.serialize_entry("payload", payload)?;
            }
            Self::Remount { reason } => {
                map.serialize_entry("kind", "remount")?;
                map.serialize_entry("reason", reason)?;
            }
            Self::Custom { kind, payload } => {
                map.serialize_entry("kind", kind)?;
                map.serialize_entry("payload", payload)?;
            }
            Self::Append { target, html } => {
                map.serialize_entry("kind", "append")?;
                map.serialize_entry("target", target)?;
                map.serialize_entry("html", html)?;
            }
            Self::StreamInsert {
                name,
                key,
                html,
                at,
            } => {
                map.serialize_entry("kind", "stream_insert")?;
                map.serialize_entry("name", name)?;
                map.serialize_entry("key", key)?;
                map.serialize_entry("html", html)?;
                map.serialize_entry("at", at.wire_position())?;
                if let Some(limit) = at.max_items() {
                    map.serialize_entry("limit", &limit)?;
                }
            }
            Self::StreamDelete { name, key } => {
                map.serialize_entry("kind", "stream_delete")?;
                map.serialize_entry("name", name)?;
                map.serialize_entry("key", key)?;
            }
        }
        map.end()
    }
}
