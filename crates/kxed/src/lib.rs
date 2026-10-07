//! kxed 是官方默认组装与便利 facade。应用也可以直接组合独立 capability
//! crate、官方 plugin crate 和第三方 plugin；Fabric node API 不进入 [`prelude`]。
//! 能力类型按 [`task`](mod@task)、[`event`](mod@event)、[`resident`](mod@resident) 模块分组列出，根路径 `kxed::TaskService` 等写法同样可用。

#![cfg_attr(docsrs, feature(doc_cfg))]

extern crate self as kxed;

pub use axum;
pub use metrics;
pub use serde;
pub use serde_json;
pub use tower_http;
pub use tracing;

/// Tokio 原样再导出，`main` 与 `test` 换成自带 `crate = "kxed::tokio"` 的包装：
/// 只依赖 kxed、没有把 `tokio` 引入作用域的应用也能直接写 `#[kxed::tokio::main]`。
pub mod tokio {
    pub use ::tokio::*;
    #[doc(hidden)]
    pub use ::tokio::{main as __main, test as __test};
    pub use kxed_macros::{tokio_main as main, tokio_test as test};
}

/// handler 常用 extractor；`multipart` feature 打开 axum 的 multipart 解析，总量受 `server.http.max_body_bytes` 约束。
pub mod extract {
    #[cfg(feature = "multipart")]
    #[cfg_attr(docsrs, doc(cfg(feature = "multipart")))]
    pub use axum::extract::{multipart::MultipartError, Multipart};
    pub use axum::extract::{Json, Path, Query, State};
    pub use axum::Form;
    #[cfg(feature = "validate")]
    #[cfg_attr(docsrs, doc(cfg(feature = "validate")))]
    pub use kxed_core::Valid;
}

/// 与 [`extract::Valid`] 配套的 garde；它的 derive 展开引用 `::garde`，
/// 写 `#[derive(garde::Validate)]` 的应用要在 Cargo.toml 直接依赖同版本的 `garde`。
#[cfg(feature = "validate")]
#[cfg_attr(docsrs, doc(cfg(feature = "validate")))]
pub use kxed_core::garde;

#[cfg(test)]
use axum::http::StatusCode;
pub use axum::Router as AxumRouter;
pub use bytes::{Bytes, BytesMut};
pub use kxed_core::access;
#[cfg(not(any(
    feature = "seaorm-postgres",
    feature = "seaorm-mysql",
    feature = "seaorm-sqlite"
)))]
pub use kxed_core::audit;
pub use kxed_core::{
    config_schema_error, config_section, Authenticated, CallFailure, CallRetry, ConfigError,
    ConfigLoader, ConfigRepository, ConfigSection, ConfigSources, ConnectionSink,
    EnvironmentSource, ExposeSecret, FailureClass, Guard, GuardName, GuardNameError,
    HttpDrainSignal, Identity, IdentityError, IdentitySet, IdentitySetError, PushError,
    RequestContext, Retried, Secret, SecretString, WsRoutes,
};
pub(crate) use kxed_event::event_json_from_parts;
#[doc(hidden)]
pub use kxed_event::{
    __event_codec, EventCodecReg, EventJsonResult, EventOn, EventOnOutcome, OnCall, OnDelivery,
    OnFut,
};
#[doc(hidden)]
pub use kxed_event::{event_json_result, postcard_from};
/// Event 能力：`ctx.emit` 与 [`AppCtxDurableEvents::emit_durable`] 的类型和错误。
pub mod event {
    pub use crate::assembly::{AppCtxDurableEvents, EmitDurableError};
    pub use kxed_event::{
        event, on, AppCtxEvents, EncodedEvent, Event, EventCapability, EventJsonError,
        EventMetricsSnapshot, EventPlugin, EventService,
    };
}
#[doc(no_inline)]
pub use event::*;
use kxed_fabric::{
    AskErr, ConnId, Dest, Envelope, FabricConfig as InternalFabricConfig, FabricHandle,
    MailboxHandler, TopicId, KIND_BROADCAST, KIND_BROADCAST_EVENT, KIND_CONNECTION_EVENT,
    KIND_CONNECTION_PUSH, KIND_EVENT, KIND_PRESENCE_EVICT, KIND_PRESENCE_PUT, KIND_PRESENCE_SYNC,
};
#[cfg(any(
    feature = "seaorm-postgres",
    feature = "seaorm-mysql",
    feature = "seaorm-sqlite"
))]
#[cfg_attr(
    docsrs,
    doc(cfg(any(
        feature = "seaorm-postgres",
        feature = "seaorm-mysql",
        feature = "seaorm-sqlite"
    )))
)]
pub use kxed_plugin_seaorm::audit;

pub use kxed_presence::BroadcastError;
#[cfg(test)]
use kxed_presence::CONNECTION_OUTBOUND_CAPACITY;
use kxed_presence::{ClientFrame, PresenceRuntime};
use protocol::http::serve as http_serve;
use protocol::http::{bind as http_bind, health_router, HttpState, MetricsRenderer};
#[cfg(test)]
use serde::Serialize;
#[cfg(test)]
use std::net::SocketAddr;
#[cfg(test)]
use std::sync::atomic::{AtomicBool, Ordering};
#[cfg(test)]
use std::sync::Arc;
#[cfg(test)]
use std::time::Duration;
#[cfg(test)]
use std::time::Instant;

#[doc(hidden)]
pub use kxed_core::{key_of, AppErr as __AppErr};
use kxed_fabric::{AskHandlerError, NodeCapabilities};
pub use kxed_fabric::{Reject, Uid};
/// 被标注的 `async fn` 首参是 `&AppCtx`，调用它就是一次 dispatch：调用方传自己的上下文选路，`N=1` 在本进程执行，`N>1` 由有执行资格的进程执行；函数体内首参是执行进程的上下文，不带调用方身份。
/// # Errors
/// 函数自己的 `Err(E)` 原样送回调用方；选路、传输与超时失败产生 [`DispatchError`]，再经 `From<DispatchError>` 转成 `E`。
/// ```no_run
/// use kxed::axum::http::StatusCode;
/// use kxed::prelude::*;
///
/// #[derive(Serialize, Deserialize)]
/// enum ReviewError {
///     Blocked(String),
///     Dispatch(DispatchError),
/// }
///
/// impl From<DispatchError> for ReviewError {
///     fn from(error: DispatchError) -> Self {
///         Self::Dispatch(error)
///     }
/// }
///
/// #[dispatch]
/// async fn review(_ctx: &AppCtx, text: String) -> Result<usize, ReviewError> {
///     match text.split_whitespace().find(|word| *word == "spam") {
///         Some(word) => Err(ReviewError::Blocked(word.to_owned())),
///         None => Ok(text.split_whitespace().count()),
///     }
/// }
///
/// async fn check(ctx: &AppCtx, text: String) -> Result<usize, AppErr> {
///     review(ctx, text).await.map_err(|error| match error {
///         ReviewError::Blocked(word) => AppErr::new(StatusCode::UNPROCESSABLE_ENTITY, format!("text contains {word}")).with_code("text_blocked"),
///         ReviewError::Dispatch(error) => AppErr::from(error),
///     })
/// }
/// # fn main() {}
/// ```
pub use kxed_macros::dispatch;
pub use kxed_macros::{event, on};
#[doc(hidden)]
pub use kxed_resident::{
    accepts_message, decode_reply, decodes, dispatch_message, encode_message, erased_handle,
    erased_resident, resident_wire_shape, MessageHandlerReg, ResidentCall, ResidentReply,
};
pub use kxed_resident::{handles, resident};
/// Resident 能力：`ResidentRef::call` 与 `notify` 失败返回 [`ResidentCallError`]，
/// `ctx.resident` 与 `ResidentId::new` 分别返回 [`ResidentError`] 与 [`ResidentIdError`]。
pub mod resident {
    pub use kxed_resident::{
        handles, resident, AppCtxResidents, DeactivateReason, Handles, HandlesRegistered,
        OwnershipToken, PlacementMetricsSnapshot, PlacementWatch, Resident, ResidentCallError,
        ResidentCallFuture, ResidentCallRetry, ResidentCapability, ResidentCtx, ResidentError,
        ResidentId, ResidentIdError, ResidentIdentity, ResidentMessage, ResidentMetricsSnapshot,
        ResidentNotifyFuture, ResidentPlugin, ResidentRef, ResidentRegistrationError,
        ResidentService, ResidentSettingBound, ResidentSettingRule, ResidentSettings,
        ResidentSettingsError,
    };
}
#[doc(hidden)]
pub use kxed_resident::{validate_residents, ResidentDecl};
pub use kxed_task::storage as task_storage;
#[doc(no_inline)]
pub use resident::*;
/// Task 与 Cron 能力：提交返回 `TaskSubmitError`，`TaskHandle::result` 返回 `ResultReadError`，
/// `TaskService` 的查询与控制返回 `TaskLookupError`、`TaskControlError`，Cron 对应 `Cron*Error`。
pub mod task {
    pub use kxed_task::storage;
    pub use kxed_task::{
        task, AfterTrigger, AppCtxTasks, AtTrigger, CancelOutcome, CancellationToken, ChildKey,
        ChildOutcomeOf, CronCancelOutcome, CronControlError, CronHandle, CronLookupError,
        CronOccurrence, CronOccurrenceCursor, CronOccurrenceId, CronReadError, CronSchedule,
        CronScheduleError, CronScheduleId, DeadLetter, DeadLetterCursor, DeadLetterPage,
        DeadLetterQuery, IdempotencyKey, InstanceTrigger, MapChildOutcome, MapCtx, MapEmitError,
        MapReduceTask, MapReport, MapTask, NormalTask, ParseCronOccurrenceIdError,
        ParseCronScheduleIdError, ParseTaskIdError, QueueSettings, ReduceCtx, ResultReadError,
        RetryPolicy, RetryableFailure, TaskAffinity, TaskControlError, TaskCtx, TaskDeclaration,
        TaskFailure, TaskFuture, TaskHandle, TaskId, TaskKeyError, TaskLookupError, TaskMode,
        TaskOptions, TaskOptionsError, TaskOrigin, TaskOutcome, TaskPlugin, TaskPriority,
        TaskRegistrationError, TaskRegistryError, TaskResult, TaskService, TaskServiceError,
        TaskSettingRule, TaskSettings, TaskSettingsError, TaskSpec, TaskStatus, TaskStatusError,
        TaskSubmitError, Tasks, TriggerError,
    };
}
pub use kxed_task::task;
/// `#[task]` 省略 `max_input`、`max_result` 时展开成 `<kxed>::DEFAULT_TASK_*_BYTES`；公开路径是 `kxed::limits`。
#[doc(hidden)]
pub use kxed_task::{DEFAULT_TASK_INPUT_BYTES, DEFAULT_TASK_RESULT_BYTES};
#[cfg(test)]
use plugin::Plugin;
#[cfg(test)]
use plugin::PluginManager;
use plugin::{PluginError, PluginId, PluginResult, PublicHttpGraphs, SealedHttpPipeline};
#[doc(no_inline)]
pub use task::*;

mod api;
mod app;
mod assembly;
mod connection;
mod context;
mod events;
#[cfg(feature = "fuzz")]
#[doc(hidden)]
pub mod fuzz_entry;
mod jobs;
pub mod limits;
mod log_window;
pub mod logging;
mod mailbox;
mod outbound;
pub mod plugin;
pub mod plugins;
pub mod prelude;
mod protocol;
mod runtime;
mod serialization;
mod telemetry;
#[cfg(feature = "testing")]
#[cfg_attr(docsrs, doc(cfg(feature = "testing")))]
pub mod testing;
mod topic;

pub use api::{AppErr, Result};
pub use app::{
    config_check_requested, AddrFile, App, ConfigReport, DeclaredIdentity, IdentityKind, Running,
    Supervised, CONFIG_CHECK_VARIABLE,
};
pub(crate) use connection::ConnCtx;
pub(crate) use connection::{
    create_connection, validate_binary_frame, ConnInner, ConnectionOwnerGuard,
    ConnectionTermination, ConnectionWire, TopicSink,
};
pub use context::{AppCtx, AppCtxPresence, AppCtxPush};
pub(crate) use context::{HttpRequestBody, HttpRequestGuard, HttpRequestLabels};
pub(crate) use events::{
    bounded_websocket_text, broadcast_with_runtime, event_frame, event_json_category,
    event_json_reject, event_websocket_text, push_with_runtime, validated_websocket_text,
};
#[cfg(test)]
pub(crate) use events::{
    event_json_bytes, fanout_local, websocket_event_frame, UTF8_PROBE_CODEC, UTF8_PROBE_VALIDATIONS,
};
pub(crate) use jobs::check_kind_collision;
#[allow(unused_imports)]
pub(crate) use limits::*;
#[cfg(test)]
pub(crate) use mailbox::dispatch_error_from_ask;
pub use mailbox::DispatchError;
pub(crate) use mailbox::DispatchReg;

/// 宏展开的实现入口，不属于公开 API，任何版本都可能变化。
#[doc(hidden)]
pub mod __private {
    pub use crate::mailbox::{
        dispatch_error_from_reject, dispatch_local_until, dispatch_remote, dispatch_remote_until,
        dispatch_remote_until_detailed, dispatch_reply_bytes, dispatch_request,
        dispatch_request_bytes, dispatch_route, DispatchCall, DispatchError, DispatchFut,
        DispatchProbe, DispatchReg, DispatchRemoteError, DispatchReply, DispatchRequest,
        DispatchRoute, ExactLocal, PostcardLocal, SelectExact, SelectPostcard, WireExact,
        DISPATCH_KIND,
    };
    pub use crate::serialization::{postcard_bytes, postcard_bytes_prefixed};
    pub use bytes::Bytes;
    pub use inventory;
    pub use kxed_core::{key_of, AppCtx, WireShape, WireSurface};
    pub use kxed_event::postcard_from;
    pub use kxed_fabric::AskHandlerError;
}
pub(crate) use mailbox::{render_dispatch_metrics, AppMailbox, HandlerSlot};
pub(crate) use outbound::datagram::{
    DatagramReceiver, DatagramSender, QueuedDatagram, UdpFrameSink,
};
pub(crate) use outbound::{
    frame_send_reject, BytePermits, ClientFrameReceiver, ClientFrameSender, ConnectionFrame,
    QueuedClientFrame, CONNECTION_OUTBOUND_BYTE_CAPACITY, PROCESS_OUTBOUND_BYTE_CAPACITY,
};
pub use protocol::http::sse;
pub(crate) use protocol::{
    mount_ws_routes, spawn_tcp_accept, spawn_udp_expirer, spawn_udp_receive, spawn_udp_writer,
    track_http_requests,
};
#[cfg(test)]
pub(crate) use protocol::{new_connection, new_ws_connection};
pub use protocol::{Router, Tcp, TcpService, Udp, UdpService, Ws, WsExt, WsFrame};

/// `TcpService::codec` 接受的 tokio-util 编解码器；默认分帧等价于 little-endian、4 字节长度的 `LengthDelimitedCodec`。
pub mod codec {
    pub use tokio_util::codec::{
        AnyDelimiterCodec, BytesCodec, Decoder, Encoder, LengthDelimitedCodec, LinesCodec,
    };
}
pub use runtime::RuntimeConfig;
#[cfg(test)]
pub(crate) use runtime::{
    boot_runtime, boot_runtime_with, TrackedChildTask, HTTP_OPERATIONS_CAPACITY,
};
pub(crate) use runtime::{
    compose_runtime, validate_task_concurrency, validate_task_settings, validate_udp_idle_timeout,
    ConnectionAdmission, ConnectionProtocol, ConnectionReject, FabricKernel, FabricState,
    HttpConnectionLimit, HttpConnectionPermit, HttpListener, HttpRequestAdmission, HttpTimeouts,
    ListenerBinds, ReceiverRejectMetrics, Runtime, RuntimeComponents, RuntimeOwner,
    RuntimeSettings, RuntimeTask, TcpFn, TransportLimits, UdpFn, WsRoute, APP_SLOT,
    MAX_APP_VERSION_BYTES, UDP_BINDING_SHARDS, UDP_EXPIRY_BATCH, UDP_HANDLER_CAPACITY,
    UNMATCHED_ROUTE,
};
pub(crate) use runtime::{wait_for_watch, RuntimeConfigParts, ShutdownSignals};
pub(crate) use serialization::{event_postcard_bytes, postcard_bytes_prefixed, postcard_encode};
pub(crate) use topic::{
    TopicFanout, TopicSnapshot, TOPICS_PER_CONNECTION_CAPACITY, TOPIC_MEMBERSHIPS_PER_CONNECTION,
};
#[cfg(test)]
pub(crate) use topic::{TOPIC_COPY_PROBE, TOPIC_COPY_PROBE_COPIES};

#[doc(hidden)]
pub use kxed_core::{AppCtx as __AppCtx, WireShape as __WireShape, WireSurface as __WireSurface};
#[doc(hidden)]
pub use kxed_event::__inventory;
#[doc(hidden)]
pub use serde as __serde;

#[cfg(test)]
mod tests;

#[cfg(doctest)]
#[doc = include_str!("../README.md")]
mod readme_examples {}
#[cfg(doctest)]
#[doc = include_str!("../../../docs/PLUGIN.md")]
#[doc = include_str!("../../../docs/SPEC.md")]
#[cfg_attr(feature = "livecell-sdui", doc = include_str!("../../../docs/LIVECELL-COMPONENT.md"))]
mod contract_examples {}
