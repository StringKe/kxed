use crate::{codec::event_postcard_bytes, registry::event_codec_registration, Bytes, Reject};
use serde::Serialize;
use std::sync::{Arc, OnceLock};

pub trait Event: Serialize + Send + Sync + 'static {
    const IDENTITY: &'static str;
    const KIND: &'static str;
    /// 跨进程信封携带的 schema 版本，接收侧不匹配即丢弃。没有默认值：改动
    /// wire 形状的人必须显式抬升，否则滚动升级期新旧定义会互相错解。
    const VERSION: u32;

    fn emit(self) -> Result<(), Reject>
    where
        Self: Sized,
    {
        crate::service::emit(self)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EventJsonError {
    MissingCodec,
    Decode,
    Encode,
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

    pub fn from_parts(codec: [u8; 16], body: Bytes) -> Result<Self, Reject> {
        if body.len() > kxed_fabric::MAX_PAYLOAD {
            return Err(Reject::TooLarge);
        }
        Ok(Self {
            codec,
            body,
            json: Arc::new(OnceLock::new()),
        })
    }

    pub fn codec(&self) -> [u8; 16] {
        self.codec
    }

    pub fn body(&self) -> &Bytes {
        &self.body
    }

    pub fn into_body(self) -> Bytes {
        self.body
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
