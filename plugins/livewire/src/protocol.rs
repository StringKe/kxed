use serde::ser::SerializeMap;
use serde::{Deserialize, Serialize, Serializer};
use serde_json::Value;
use std::fmt::{Display, Formatter};

pub const PROTOCOL_VERSION: u16 = 1;
pub const MAX_CLIENT_MESSAGE_BYTES: usize = 64 * 1024;
pub const MAX_BROWSER_RESPONSE_BYTES: usize = 16 * 1024 * 1024;
pub const MAX_BROWSER_RESPONSE_CHUNKS: usize = 512;
pub const MAX_BROWSER_HTML_BYTES: usize = 8 * 1024 * 1024;
pub const MAX_BROWSER_OPERATIONS: usize = 128;
pub const MAX_BROWSER_RETURNS: usize = 128;
pub const MAX_BROWSER_EFFECTS: usize = 256;
pub const MAX_BROWSER_ASSETS: usize = 128;
pub const MAX_BROWSER_DISPATCHES: usize = 256;
pub const MAX_BROWSER_DISPATCH_PARAMS: usize = 128;
pub const MAX_BROWSER_JSON_DEPTH: usize = 32;
pub const MAX_BROWSER_JSON_NODES: usize = 65_536;
pub const MAX_BROWSER_JSON_OBJECT_PROPERTIES: usize = 256;
pub const MAX_BROWSER_JSON_ARRAY_ITEMS: usize = 4_096;
pub const MAX_BROWSER_JSON_STRING_BYTES: usize = 1024 * 1024;
pub const MAX_BROWSER_WIRE_FIELD_BYTES: usize = 256;
pub const MAX_BROWSER_EFFECT_KIND_BYTES: usize = 64;
pub const MAX_BROWSER_URL_BYTES: usize = 16 * 1024;
pub const MAX_BROWSER_ASSET_KEY_BYTES: usize = 1024;
pub const MAX_BROWSER_SAFE_INTEGER: u64 = 9_007_199_254_740_991;
pub const DEFAULT_MAX_RESPONSE_BYTES: usize = 12 * 1024 * 1024;
pub const DEFAULT_MAX_HTML_BYTES: usize = MAX_BROWSER_HTML_BYTES;
pub const DEFAULT_MAX_OPERATIONS: usize = MAX_BROWSER_OPERATIONS;

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct ClientMessage {
    pub version: u16,
    pub connection: String,
    pub page: String,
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
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct ComponentUpdate {
    pub path: String,
    pub value: Value,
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
        if bytes.len() > max_bytes {
            return Err(ProtocolError::MessageTooLarge { limit: max_bytes });
        }
        let message: Self = serde_json::from_slice(bytes).map_err(ProtocolError::InvalidJson)?;
        message.validate_fields(max_operations)?;
        Ok(message)
    }

    pub fn validate(&self) -> Result<(), ProtocolError> {
        self.validate_with_limits(MAX_CLIENT_MESSAGE_BYTES, DEFAULT_MAX_OPERATIONS)
    }

    pub fn validate_with_limits(
        &self,
        max_bytes: usize,
        max_operations: usize,
    ) -> Result<(), ProtocolError> {
        self.validate_fields(max_operations)?;
        let encoded = serde_json::to_vec(self).map_err(ProtocolError::InvalidJson)?;
        if encoded.len() > max_bytes {
            return Err(ProtocolError::MessageTooLarge { limit: max_bytes });
        }
        Ok(())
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
            ("target", self.target.as_str()),
        ] {
            if value.is_empty() {
                return Err(ProtocolError::EmptyField(field));
            }
            if value.len() > 256 {
                return Err(ProtocolError::FieldTooLong(field));
            }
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
            ClientKind::Connect | ClientKind::Navigate | ClientKind::Drop
                if !self.updates.is_empty() || !self.calls.is_empty() =>
            {
                return Err(ProtocolError::InvalidOperations);
            }
            _ => {}
        }
        for update in &self.updates {
            validate_operation_name("update path", &update.path)?;
        }
        for call in &self.calls {
            validate_operation_name("call method", &call.method)?;
        }
        Ok(())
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
pub enum ClientKind {
    Connect,
    Event,
    Query,
    Navigate,
    Drop,
}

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

#[derive(Debug)]
pub enum ProtocolError {
    InvalidJson(serde_json::Error),
    UnsupportedVersion(u16),
    EmptyField(&'static str),
    FieldTooLong(&'static str),
    MessageTooLarge { limit: usize },
    TooManyOperations { limit: usize },
    MissingOperations,
    InvalidOperations,
    InvalidEffectKind,
    ReservedEffectKind,
}

impl Display for ProtocolError {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::InvalidJson(_) => formatter.write_str("invalid Livewire JSON message"),
            Self::UnsupportedVersion(version) => {
                write!(formatter, "unsupported Livewire protocol version {version}")
            }
            Self::EmptyField(field) => {
                write!(formatter, "Livewire field {field} must not be empty")
            }
            Self::FieldTooLong(field) => {
                write!(formatter, "Livewire field {field} exceeds 256 bytes")
            }
            Self::MessageTooLarge { limit } => {
                write!(formatter, "Livewire message exceeds {limit} bytes")
            }
            Self::TooManyOperations { limit } => {
                write!(formatter, "Livewire message exceeds {limit} operations")
            }
            Self::MissingOperations => {
                formatter.write_str("Livewire event or query requires an operation")
            }
            Self::InvalidOperations => {
                formatter.write_str("Livewire command does not accept these operations")
            }
            Self::InvalidEffectKind => formatter.write_str("Livewire effect kind is invalid"),
            Self::ReservedEffectKind => {
                formatter.write_str("Livewire custom effect uses a reserved kind")
            }
        }
    }
}

impl std::error::Error for ProtocolError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::InvalidJson(error) => Some(error),
            _ => None,
        }
    }
}

#[cfg(test)]
#[path = "protocol/tests.rs"]
mod tests;
