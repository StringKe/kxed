//! 服务端类型化事件能力：提供编译期校验的事件注册表、有界进程内与跨节点扇出队列、超时与 panic 隔离及运行指标。

mod codec;
mod config;
mod context;
mod contract;
mod ctx;
#[cfg(feature = "task")]
pub mod durable;
mod emitter;
mod fanout;
mod handler;
mod metrics;
mod plugin;
mod registry;
mod service;
#[cfg(feature = "testing")]
pub mod testing;
mod wire;

pub use crate::fabric::Reject;
pub use bytes::Bytes;
pub use config::EventConfig;
pub use context::{
    DEFAULT_MAX_EVENT_HOPS, EventPropagation, MAX_ALLOWED_EVENT_HOPS, current_event_hop_depth,
    current_event_propagation, sync_within_event_propagation, within_event_propagation,
};
pub use contract::{EncodedEvent, Event, EventJsonError};
pub use ctx::AppCtxEventFanout;
#[cfg(feature = "task")]
pub use durable::{AppCtxEvent, Emit, EmitError};
pub use emitter::{
    EmitOptions, PendingRuntimeEvent, PendingRuntimeEvents, RuntimeDeliveryMode, RuntimeEmitError,
    RuntimeEventEmitter,
};
#[doc(hidden)]
pub use handler::{invoke_durable, is_in_event_handler};
pub use kxed_macros::{event, on};
pub use metrics::EventMetricsSnapshot;
pub use plugin::{EventCapability, EventPlugin};
pub use service::EventService;

#[doc(hidden)]
pub use codec::{
    decode_payload, encode_event, event_json_result, payload_bytes, payload_bytes_capped,
    postcard_bytes, postcard_from,
};
#[doc(hidden)]
pub use registry::{
    __event_codec, DeliveryTask, DurableOnName, EventCodecRegistration, EventJsonResult, EventOn,
    EventOnOutcome, OnCall, OnDelivery, OnFuture, declared_event, durable_handler, durable_name,
    durable_subscribers, event_json_from_parts, has_durable_subscribers,
};
#[doc(hidden)]
pub use wire::{
    EVENT_FRAME_OVERHEAD, EventFrame, EventWireError, decode_event_frame, encode_event_frame,
    event_payload_limit,
};

#[doc(hidden)]
pub use inventory as __inventory;
#[doc(hidden)]
pub use kxed_core::{AppCtx as __AppCtx, WireShape as __WireShape, WireSurface as __WireSurface};
#[doc(hidden)]
pub use serde as __serde;
