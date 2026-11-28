use crate::fabric::Reject;
use bytes::Bytes;
use serde::{Deserialize, Serialize};
use std::sync::{Arc, OnceLock};
use tokio::sync::mpsc;

#[derive(Default)]
#[doc(hidden)]
pub struct EventFrameState {
    json: OnceLock<Result<Bytes, FrameJsonError>>,
    text: OnceLock<Result<Box<dyn std::any::Any + Send + Sync>, FrameJsonError>>,
    retention: OnceLock<Option<FrameRetentionLease>>,
}

impl std::fmt::Debug for EventFrameState {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("EventFrameState")
            .field("json", &self.json.get())
            .field("text", &self.text.get().is_some())
            .field("retained", &self.retention.get().is_some())
            .finish()
    }
}

#[derive(Clone)]
#[doc(hidden)]
pub struct FrameRetentionLease {
    _permit: Arc<dyn std::any::Any + Send + Sync>,
}

impl FrameRetentionLease {
    fn new(permit: Box<dyn std::any::Any + Send + Sync>) -> Self {
        Self {
            _permit: Arc::from(permit),
        }
    }
}

/// 投向客户端连接的出站帧：类型化领域事件帧或原始字节帧。
#[derive(Debug, Serialize, Deserialize)]
pub enum ClientFrame {
    Event {
        codec: [u8; 16],
        body: Bytes,
        #[serde(skip)]
        websocket: Arc<EventFrameState>,
    },
    Bytes(Bytes),
}

/// 将事件帧渲染为 WebSocket JSON 载荷时的错误分类。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FrameJsonError {
    MissingCodec,
    Decode,
    Encode,
    TooLarge,
}

impl FrameJsonError {
    /// 映射为底层投递拒绝原因 [`Reject`]。
    pub fn reject(self) -> Reject {
        match self {
            Self::TooLarge => Reject::TooLarge,
            Self::Encode => Reject::Encode,
            Self::MissingCodec | Self::Decode => Reject::NoRoute,
        }
    }
}

/// 单帧校验与出站投递失败的原因。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FrameDeliveryError {
    Reject(Reject),
    EventJson(FrameJsonError),
}

impl FrameDeliveryError {
    /// 映射为底层投递拒绝原因 [`Reject`]。
    pub fn reject(self) -> Reject {
        match self {
            Self::Reject(reject) => reject,
            Self::EventJson(error) => error.reject(),
        }
    }
}

impl From<Reject> for FrameDeliveryError {
    fn from(value: Reject) -> Self {
        Self::Reject(value)
    }
}

impl From<FrameJsonError> for FrameDeliveryError {
    fn from(value: FrameJsonError) -> Self {
        Self::EventJson(value)
    }
}

type FrameValidationFn = fn(&ClientFrame) -> Result<usize, FrameDeliveryError>;

#[derive(Clone, Copy)]
pub(super) enum FrameWire {
    Binary,
    WebSocket,
}

/// 连接发送端校验器：按协议类型（二进制流或 WebSocket）校验单帧合法性并计算线路字节开销。
#[derive(Clone, Copy)]
pub struct FrameValidator {
    pub(super) wire: FrameWire,
    validate: FrameValidationFn,
}

impl FrameValidator {
    #[doc(hidden)]
    pub const fn binary(validate: FrameValidationFn) -> Self {
        Self {
            wire: FrameWire::Binary,
            validate,
        }
    }

    #[doc(hidden)]
    pub const fn websocket(validate: FrameValidationFn) -> Self {
        Self {
            wire: FrameWire::WebSocket,
            validate,
        }
    }

    pub(super) fn call(self, frame: &ClientFrame) -> Result<usize, FrameDeliveryError> {
        (self.validate)(frame)
    }
}

/// 向客户端连接队列非阻塞入队失败的原因。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FrameSendError {
    Full,
    Closed,
}

/// 单条客户端连接的非阻塞出站发送与主动关闭契约。
pub trait FrameSink: Send + Sync {
    fn try_send(&self, frame: ClientFrame, wire_bytes: usize) -> Result<(), FrameSendError>;
    fn is_closed(&self) -> bool;

    /// 单登录闸门抢占这条连接时调用，实现方应主动终止底层连接；调用发生在 Presence 锁外，可以回调 `PresenceRuntime`。
    /// 远端抢占在 Fabric session reader 上调用它，阻塞会推迟该 session 后续入站帧。
    /// 默认实现只让路由摘除生效，适用于生命周期完全由 sink 引用计数决定的 channel sink。
    fn close(&self) {}

    /// 按 uid 强制断开时调用，WebSocket 实现应把 `reason.code()` 写进 close 帧；默认退回 [`FrameSink::close`]。
    fn close_with(&self, reason: kxed_core::CloseReason) {
        let _ = reason;
        self.close();
    }
}

impl FrameSink for mpsc::Sender<ClientFrame> {
    fn try_send(&self, frame: ClientFrame, _wire_bytes: usize) -> Result<(), FrameSendError> {
        mpsc::Sender::try_send(self, frame).map_err(|error| match error {
            mpsc::error::TrySendError::Full(_) => FrameSendError::Full,
            mpsc::error::TrySendError::Closed(_) => FrameSendError::Closed,
        })
    }

    fn is_closed(&self) -> bool {
        mpsc::Sender::is_closed(self)
    }
}

impl ClientFrame {
    pub fn event(codec: [u8; 16], body: Bytes) -> Self {
        Self::Event {
            codec,
            body,
            websocket: Arc::new(EventFrameState::default()),
        }
    }

    pub fn event_with_websocket(codec: [u8; 16], body: Bytes, websocket_bytes: Bytes) -> Self {
        let state = EventFrameState::default();
        let _ = state.json.set(Ok(websocket_bytes));
        Self::Event {
            codec,
            body,
            websocket: Arc::new(state),
        }
    }

    pub fn websocket_bytes(
        &self,
        render: impl FnOnce(&[u8; 16], &[u8]) -> Result<Bytes, FrameJsonError>,
    ) -> Result<Bytes, FrameJsonError> {
        let Self::Event {
            codec,
            body,
            websocket,
        } = self
        else {
            return Err(FrameJsonError::Decode);
        };
        websocket.json.get_or_init(|| render(codec, body)).clone()
    }

    #[doc(hidden)]
    pub fn websocket_text<T>(
        &self,
        validate: impl FnOnce() -> Result<T, FrameJsonError>,
    ) -> Result<T, FrameJsonError>
    where
        T: Clone + Send + Sync + 'static,
    {
        let Self::Event { websocket, .. } = self else {
            return Err(FrameJsonError::Decode);
        };
        let cached = websocket.text.get_or_init(|| {
            validate().map(|text| Box::new(text) as Box<dyn std::any::Any + Send + Sync>)
        });
        match cached {
            Ok(text) => text
                .downcast_ref::<T>()
                .cloned()
                .ok_or(FrameJsonError::Encode),
            Err(error) => Err(*error),
        }
    }

    #[doc(hidden)]
    pub fn retained_bytes(&self) -> usize {
        match self {
            Self::Event {
                body, websocket, ..
            } => body.len().saturating_add(websocket.json_bytes()),
            Self::Bytes(bytes) => bytes.len(),
        }
    }

    /// `reserve` 返回的许可由全部持有这帧的连接共用，最后一个持有者放下时才释放；宿主可以包一层在释放时做通知。
    #[doc(hidden)]
    pub fn retain_shared_bytes(
        &self,
        reserve: impl FnOnce(
            usize,
        )
            -> Result<Option<Box<dyn std::any::Any + Send + Sync>>, FrameSendError>,
    ) -> Result<Option<FrameRetentionLease>, FrameSendError> {
        let Self::Event { websocket, .. } = self else {
            return Ok(None);
        };
        if let Some(retention) = websocket.retention.get() {
            return Ok(retention.clone());
        }
        let retention = reserve(self.retained_bytes())?.map(FrameRetentionLease::new);
        if websocket.retention.set(retention.clone()).is_ok() {
            Ok(retention)
        } else {
            Ok(websocket.retention.get().cloned().flatten())
        }
    }

    pub fn encode(&self) -> Result<Bytes, Reject> {
        postcard::to_allocvec(self)
            .map(Bytes::from)
            .map_err(|_| Reject::TooLarge)
    }

    pub fn decode(bytes: &[u8]) -> Result<Self, postcard::Error> {
        match postcard::take_from_bytes(bytes)? {
            (frame, []) => Ok(frame),
            _ => Err(postcard::Error::DeserializeBadEncoding),
        }
    }
}

impl EventFrameState {
    fn json_bytes(&self) -> usize {
        self.json
            .get()
            .and_then(|result| result.as_ref().ok())
            .map_or(0, Bytes::len)
    }
}

impl Clone for ClientFrame {
    fn clone(&self) -> Self {
        match self {
            Self::Event {
                codec,
                body,
                websocket,
            } => Self::Event {
                codec: *codec,
                body: body.clone(),
                websocket: websocket.clone(),
            },
            Self::Bytes(bytes) => Self::Bytes(bytes.clone()),
        }
    }
}

impl PartialEq for ClientFrame {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (
                Self::Event {
                    codec: left_codec,
                    body: left_body,
                    ..
                },
                Self::Event {
                    codec: right_codec,
                    body: right_body,
                    ..
                },
            ) => left_codec == right_codec && left_body == right_body,
            (Self::Bytes(left), Self::Bytes(right)) => left == right,
            _ => false,
        }
    }
}

impl Eq for ClientFrame {}
