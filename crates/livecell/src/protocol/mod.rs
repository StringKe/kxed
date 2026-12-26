mod ack;
mod client;
mod effect;
mod error;
mod limits;
mod stream;

pub use ack::{
    CAP_REGION_PATCH, CAPS_HEADER, command_ack_frame, has_region_patch_cap,
    is_command_ack_requested, is_region_patch_requested, probe_frame_id,
};
pub use client::{
    ClientKind, ClientMessage, ComponentCall, ComponentUpdate, DecodedMessage, UpdatePart,
};
pub(crate) use effect::RESERVED_EFFECT_KINDS;
pub use effect::{Dispatch, Effect, RemountReason, ServerMessage};
pub use error::CommandError;
pub use limits::{
    DEFAULT_MAX_HTML_BYTES, DEFAULT_MAX_OPERATIONS, DEFAULT_MAX_RESPONSE_BYTES,
    MAX_BROWSER_ASSET_KEY_BYTES, MAX_BROWSER_ASSETS, MAX_BROWSER_DISPATCH_PARAMS,
    MAX_BROWSER_DISPATCHES, MAX_BROWSER_EFFECT_KIND_BYTES, MAX_BROWSER_EFFECTS,
    MAX_BROWSER_HTML_BYTES, MAX_BROWSER_JSON_ARRAY_ITEMS, MAX_BROWSER_JSON_DEPTH,
    MAX_BROWSER_JSON_NODES, MAX_BROWSER_JSON_OBJECT_PROPERTIES, MAX_BROWSER_JSON_STRING_BYTES,
    MAX_BROWSER_OPERATIONS, MAX_BROWSER_RESPONSE_BYTES, MAX_BROWSER_RESPONSE_CHUNKS,
    MAX_BROWSER_RETURNS, MAX_BROWSER_SAFE_INTEGER, MAX_BROWSER_URL_BYTES,
    MAX_BROWSER_WIRE_FIELD_BYTES, MAX_CLIENT_MESSAGE_BYTES, MAX_FIELD_INDEX, MAX_FIELD_PATH_GROWTH,
    MAX_FIELD_PATH_SEGMENTS, MAX_REMOUNT_TARGET_BYTES, PROTOCOL_VERSION,
};
pub use stream::StreamAt;

use std::fmt::{Display, Formatter};

#[cfg(test)]
use serde_json::Value;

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
            Self::InvalidJson(_) => formatter.write_str("invalid Livecell JSON message"),
            Self::UnsupportedVersion(version) => {
                write!(formatter, "unsupported Livecell protocol version {version}")
            }
            Self::EmptyField(field) => {
                write!(formatter, "Livecell field {field} must not be empty")
            }
            Self::FieldTooLong(field) => {
                write!(formatter, "Livecell field {field} exceeds its byte limit")
            }
            Self::MessageTooLarge { limit } => {
                write!(formatter, "Livecell message exceeds {limit} bytes")
            }
            Self::TooManyOperations { limit } => {
                write!(formatter, "Livecell message exceeds {limit} operations")
            }
            Self::MissingOperations => {
                formatter.write_str("Livecell event or query requires an operation")
            }
            Self::InvalidOperations => {
                formatter.write_str("Livecell command does not accept these operations")
            }
            Self::InvalidEffectKind => formatter.write_str("Livecell effect kind is invalid"),
            Self::ReservedEffectKind => {
                formatter.write_str("Livecell custom effect uses a reserved kind")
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
mod tests;
