use super::limits::MAX_BROWSER_EFFECT_KIND_BYTES;
use super::ProtocolError;
use serde::ser::SerializeMap;
use serde::{Serialize, Serializer};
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
pub enum Effect {
    Morph { target: String, html: String },
    Redirect { url: String },
    Navigate { url: String },
    Validation { errors: Value },
    Event { name: String, payload: Value },
    Custom { kind: String, payload: Value },
}

impl Effect {
    pub fn custom(kind: impl Into<String>, payload: Value) -> Result<Self, ProtocolError> {
        let kind = kind.into();
        if kind.is_empty() || kind.len() > MAX_BROWSER_EFFECT_KIND_BYTES {
            return Err(ProtocolError::InvalidEffectKind);
        }
        if ["morph", "redirect", "navigate", "validation", "event"].contains(&kind.as_str()) {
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
            Self::Morph { .. } | Self::Event { .. } => 3,
            Self::Redirect { .. }
            | Self::Navigate { .. }
            | Self::Validation { .. }
            | Self::Custom { .. } => 2,
        };
        let mut map = serializer.serialize_map(Some(fields))?;
        match self {
            Self::Morph { target, html } => {
                map.serialize_entry("kind", "morph")?;
                map.serialize_entry("target", target)?;
                map.serialize_entry("html", html)?;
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
            Self::Custom { kind, payload } => {
                map.serialize_entry("kind", kind)?;
                map.serialize_entry("payload", payload)?;
            }
        }
        map.end()
    }
}
