use crate::event::{codec::encode_event, registry::event_codec_registration, Bytes, Reject};
use serde::Serialize;
use std::sync::{Arc, OnceLock};

/// 经 `#[kxed::event]` 声明的类型化领域事件契约。
#[diagnostic::on_unimplemented(
    message = "`{Self}` is not an event",
    label = "`{Self}` is not declared with `#[kxed::event]`",
    note = "add `#[kxed::event]` to the struct declaration of `{Self}`"
)]
pub trait Event: Serialize + Send + Sync + 'static {
    /// 跨进程声明名，同时作为 WebSocket 信封的 `kind`；默认取类型名，可经 `#[event(name = "..")]` 指定。
    const NAME: &'static str;
}

/// 将已编码事件载荷转换为 WebSocket JSON 文本时的错误分类。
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
    /// 映射为底层投递拒绝原因 [`Reject`]。
    pub fn reject(self) -> Reject {
        match self {
            Self::TooLarge => Reject::TooLarge,
            Self::Encode => Reject::Encode,
            Self::MissingCodec | Self::Decode => Reject::NoRoute,
        }
    }
}

/// 预编码的事件载荷：持有二进制帧体并按需惰性缓存 WebSocket JSON 表示。
#[derive(Clone)]
pub struct EncodedEvent {
    codec: [u8; 16],
    body: Bytes,
    json: Arc<OnceLock<Result<Bytes, EventJsonError>>>,
}

impl EncodedEvent {
    /// 按事件编码上限将 `event` 序列化为可复用的二进制载荷。
    pub fn encode<E: Event>(event: &E) -> Result<Self, Reject> {
        Ok(Self {
            codec: crate::event::__event_codec(E::NAME),
            body: encode_event(event, crate::fabric::MAX_PAYLOAD)?,
            json: Arc::new(OnceLock::new()),
        })
    }

    /// 获取或生成供 WebSocket 广播使用的 JSON 字节载荷。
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
