//! kxed 是官方默认组装与便利 facade。应用也可以直接组合独立 capability
//! crate、官方 plugin crate 和第三方 plugin；Fabric node API 不进入 [`prelude`]。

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
}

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
    config_schema_error, Authenticated, CallFailure, CallRetry, ConfigError, ConfigLoader,
    ConfigRepository, ConfigSection, ConfigSources, EnvironmentSource, ExposeSecret, FailureClass,
    Guard, GuardName, GuardNameError, Identity, IdentityError, IdentitySet, IdentitySetError,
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
pub use kxed_event::{
    AppCtxEvents, EncodedEvent, Event, EventCapability, EventJsonError, EventMetricsSnapshot,
    EventPlugin, EventService,
};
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
pub use kxed_fabric::AskHandlerError;
use kxed_fabric::NodeCapabilities;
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
pub use kxed_resident::{erased_resident, ResidentMessage};
pub use kxed_resident::{
    resident, AppCtxResidents, DeactivateReason, Handles, OwnershipToken, PlacementMetricsSnapshot,
    PlacementWatch, Resident, ResidentCallError, ResidentCallRetry, ResidentCapability,
    ResidentCtx, ResidentError, ResidentId, ResidentIdError, ResidentIdentity,
    ResidentMetricsSnapshot, ResidentPlugin, ResidentRef, ResidentRegistrationError,
    ResidentService, ResidentSettingBound, ResidentSettingRule, ResidentSettings,
    ResidentSettingsError, IDLE_TIMEOUT_UNSET, MAX_RESIDENT_CALL_ATTEMPTS,
    MAX_RESIDENT_CALL_INITIAL_BACKOFF, MAX_RESIDENT_CALL_MAX_BACKOFF, MAX_RESIDENT_CALL_TIMEOUT,
    MAX_RESIDENT_CLAIM_CONCURRENCY, MAX_RESIDENT_CLAIM_GRACE, MAX_RESIDENT_DEACTIVATE_TIMEOUT,
    MAX_RESIDENT_IDLE_TIMEOUT, MAX_RESIDENT_ID_BUDGET, MAX_RESIDENT_ID_BYTES,
    MAX_RESIDENT_INSTANCES, MAX_RESIDENT_LEASE_TICK, MAX_RESIDENT_LEASE_TTL, MAX_RESIDENT_MAILBOX,
    MAX_RESIDENT_REDIRECTS, MAX_RESIDENT_RELEASE_TIMEOUT,
};
#[doc(hidden)]
pub use kxed_resident::{validate_residents, ResidentDecl};
pub use kxed_task::storage as task_storage;
pub use kxed_task::{
    task, AppCtxTasks, CancelOutcome, ChildKey, ChildOutcomeOf, CronCancelOutcome,
    CronControlError, CronHandle, CronLookupError, CronOccurrence, CronOccurrenceCursor,
    CronOccurrenceId, CronReadError, CronSchedule, CronScheduleError, CronScheduleId, DeadLetter,
    DeadLetterCursor, DeadLetterPage, DeadLetterQuery, IdempotencyKey, InstanceTrigger, MapContext,
    MapEmitError, MapReduceTask, MapReport, MapTask, NormalTask, QueueSettings, ReduceContext,
    ResultReadError, RetryPolicy, RetryableFailure, TaskAffinity, TaskContext, TaskControlError,
    TaskDeclaration, TaskFailure, TaskFuture, TaskHandle, TaskId, TaskLookupError, TaskMode,
    TaskOptions, TaskOptionsError, TaskOrigin, TaskOutcome, TaskPriority, TaskRegistrationError,
    TaskRegistryError, TaskService, TaskServiceError, TaskSettings, TaskSpec, TaskStatus,
    TaskStatusError, TaskSubmitError, Tasks, DEFAULT_TASK_INPUT_BYTES, DEFAULT_TASK_QUEUE,
    DEFAULT_TASK_RESULT_BYTES, MAX_AFFINITY_KEY_BYTES, MAX_AFFINITY_NAMESPACE_BYTES,
    MAX_TASK_QUEUES,
};
#[cfg(test)]
use plugin::Plugin;
#[cfg(test)]
use plugin::PluginManager;
use plugin::{PluginError, PluginId, PluginResult, PublicHttpGraphs, SealedHttpPipeline};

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
pub use app::{App, Running, Supervised};
pub use assembly::MAX_TCP_FRAME_LEN;
pub use connection::ConnCtx;
pub(crate) use connection::{
    create_connection, validate_binary_frame, ConnInner, ConnectionOwnerGuard,
    ConnectionTermination, ConnectionWire, TopicSink,
};
pub use context::{AppCtx, AppCtxPush};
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
#[cfg(test)]
pub(crate) use mailbox::dispatch_error_from_ask;
pub use mailbox::{
    dispatch_error_from_reject, dispatch_local_until, dispatch_remote, dispatch_remote_until,
    dispatch_remote_until_detailed, dispatch_reply_bytes, dispatch_request, dispatch_request_bytes,
    dispatch_route, DispatchCall, DispatchError, DispatchFut, DispatchReg, DispatchRemoteError,
    DispatchReply, DispatchRequest, DispatchRoute,
};
pub(crate) use mailbox::{render_dispatch_metrics, AppMailbox, HandlerSlot};
pub(crate) use outbound::datagram::{
    DatagramReceiver, DatagramSender, QueuedDatagram, UdpFrameSink,
};
pub(crate) use outbound::{
    frame_send_reject, BytePermits, ClientFrameReceiver, ClientFrameSender, ConnectionFrame,
    QueuedClientFrame, CONNECTION_OUTBOUND_BYTE_CAPACITY, PROCESS_OUTBOUND_BYTE_CAPACITY,
};
pub(crate) use protocol::{
    mount_ws_routes, spawn_tcp_accept, spawn_udp_expirer, spawn_udp_receive, spawn_udp_writer,
    track_http_requests,
};
#[cfg(test)]
pub(crate) use protocol::{new_connection, new_ws_connection};
pub use protocol::{
    Datagram, LengthPrefixTcpFramer, Router, Tcp, TcpDecoder, TcpFramer, UdpCtx, Ws, WsExt,
    WsFrame, MAX_TCP_PAYLOAD, MAX_UDP_PAYLOAD,
};
#[cfg(test)]
pub(crate) use runtime::{
    boot_runtime, boot_runtime_with, TrackedChildTask, HTTP_OPERATIONS_CAPACITY,
};
pub(crate) use runtime::{
    compose_runtime, validate_task_concurrency, validate_task_settings, validate_udp_idle_timeout,
    ConnectionAdmission, ConnectionProtocol, ConnectionReject, FabricKernel, FabricState,
    HttpConnectionLimit, HttpConnectionPermit, HttpListener, HttpRequestAdmission, HttpTimeouts,
    ReceiverRejectMetrics, Runtime, RuntimeComponents, RuntimeOwner, RuntimeSettings, RuntimeTask,
    TcpFn, TransportLimits, UdpFn, WsHandler, WsRoute, APP_SLOT, MAX_APP_VERSION_BYTES,
    UDP_BINDING_SHARDS, UDP_EXPIRY_BATCH, UDP_HANDLER_CAPACITY, UNMATCHED_ROUTE,
};
pub(crate) use runtime::{wait_for_watch, RuntimeConfigParts, ShutdownSignals};
pub use runtime::{
    RuntimeConfig, MAX_CONNECTION_LIMIT, MAX_HTTP_BODY_LIMIT, MAX_HTTP_IN_FLIGHT_LIMIT,
    MAX_TASK_ADMISSION_TIMEOUT_LIMIT, MAX_TASK_CONCURRENCY_LIMIT,
    MAX_TASK_REMOTE_EXECUTE_TIMEOUT_LIMIT, MAX_TASK_SCHEDULED_CAPACITY_LIMIT,
    MAX_TASK_SCHEDULED_HORIZON_LIMIT, MAX_UDP_BINDING_LIMIT, MAX_UDP_IDLE_TIMEOUT_LIMIT,
    MIN_TASK_CRON_RESUME_FENCE,
};
pub(crate) use serialization::{event_postcard_bytes, postcard_encode};
#[doc(hidden)]
pub use serialization::{postcard_bytes, postcard_bytes_prefixed};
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
pub use kxed_resident::__resident_kind_of;
#[doc(hidden)]
pub use kxed_task::__task_kind_of;
#[doc(hidden)]
pub use serde as __serde;

#[cfg(test)]
mod tests;
