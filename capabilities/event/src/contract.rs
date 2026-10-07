use crate::{codec::event_postcard_bytes, registry::event_codec_registration, Bytes, Reject};
use serde::Serialize;
use std::sync::{Arc, OnceLock};

#[diagnostic::on_unimplemented(
    message = "`{Self}` is not an event",
    label = "`{Self}` is not declared with `#[kxed::event]`",
    note = "add `#[kxed::event]` to the struct declaration of `{Self}`"
)]
pub trait Event: Serialize + Send + Sync + 'static {
    const IDENTITY: &'static str;
    const KIND: &'static str;
    /// 跨进程信封携带的 schema 版本，接收侧不匹配即丢弃。没有默认值：改动
    /// wire 形状的人必须显式抬升，否则滚动升级期新旧定义会互相错解。
    const VERSION: u32;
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
            codec: crate::__event_codec(E::IDENTITY),
            body: event_postcard_bytes(event)?,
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
