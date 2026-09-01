use super::limits::{DEFAULT_MAX_OPERATIONS, MAX_CLIENT_MESSAGE_BYTES, PROTOCOL_VERSION};
use super::ProtocolError;
use serde::{Deserialize, Serialize};
use serde_json::Value;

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
