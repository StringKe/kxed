use crate::{codec::encode_event, registry::event_codec_registration, Bytes, Reject};
use serde::Serialize;
use std::sync::{Arc, OnceLock};

#[diagnostic::on_unimplemented(
    message = "`{Self}` is not an event",
    label = "`{Self}` is not declared with `#[kxed::event]`",
    note = "add `#[kxed::event]` to the struct declaration of `{Self}`"
)]
pub trait Event: Serialize + Send + Sync + 'static {
    /// 跨进程声明名，同时是 WebSocket 信封的 `kind`；缺省取类型名，`#[event(name = "..")]` 改写。
    const NAME: &'static str;
}

#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum EventJsonError {
    #[error("event codec is not registered")]
    MissingCodec,
    #[error("event payload could not be decoded")]
    Decode,
    #[error("event could not be encoded as JSON")]
    Encode,
    #[error("event JSON exceeds the payload limit")]
    TooLarge,
}

impl EventJsonError {
    pub fn reject(self) -> Reject {
        match self {
            Self::TooLarge => Reject::TooLarge,
            Self::Encode => Reject::Encode,
            Self::MissingCodec | Self::Decode => Reject::NoRoute,
        }
    }
}

#[derive(Clone)]
pub struct EncodedEvent {
    codec: [u8; 16],
    body: Bytes,
    json: Arc<OnceLock<Result<Bytes, EventJsonError>>>,
}

impl EncodedEvent {
    pub fn encode<E: Event>(event: &E) -> Result<Self, Reject> {
        Ok(Self {
            codec: crate::__event_codec(E::NAME),
            body: encode_event(event, kxed_fabric::MAX_PAYLOAD)?,
            json: Arc::new(OnceLock::new()),
        })
    }

    pub fn websocket_json(&self) -> Result<Bytes, EventJsonError> {
        self.json
            .get_or_init(|| {
                let registration =
                    event_codec_registration(&self.codec).ok_or(EventJsonError::MissingCodec)?;
                (registration.json)(&self.body)
            })
            .clone()
    }
}

impl std::fmt::Debug for EncodedEvent {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("EncodedEvent")
            .field("codec", &self.codec)
            .field("body_bytes", &self.body.len())
            .field("json_cached", &self.json.get().is_some())
            .finish()
    }
}
