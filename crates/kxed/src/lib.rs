//! kxed 是官方默认组装与便利 facade。应用也可以直接组合独立 capability
//! crate、官方 plugin crate 和第三方 plugin；Fabric node API 不进入 [`prelude`]。

extern crate self as kxed;

pub use axum;
pub use metrics;
pub use serde;
pub use serde_json;
pub use tokio;
pub use tower_http;

#[cfg(test)]
use axum::http::StatusCode;
pub use axum::Router as AxumRouter;
pub use bytes::{Bytes, BytesMut};
#[cfg(feature = "testing")]
pub use kxed_core::testing;
pub use kxed_core::{
    ConfigError, ConfigLoader, ConfigRepository, ConfigSection, ExposeSecret, Identity,
    IdentityError, IdentitySetError, RequestContext, Secret, SecretString,
};
pub(crate) use kxed_event::event_json_from_parts;
#[doc(hidden)]
pub use kxed_event::{
    __event_codec, EventCodecReg, EventJson, EventJsonResult, EventOn, EventOnOutcome, OnCall,
    OnFut,
};
#[doc(hidden)]
pub use kxed_event::{emit_event, event_json, event_json_result, postcard_from};
pub use kxed_event::{
    EncodedEvent, Event, EventCapability, EventJsonError, EventMetricsSnapshot, EventPlugin,
    EventService, Events,
};
use kxed_fabric::{
    AskErr, ConnId, Dest, Envelope, FabricConfig as InternalFabricConfig, FabricHandle,
    MailboxHandler, TopicId, KIND_BROADCAST, KIND_BROADCAST_EVENT, KIND_CONNECTION_EVENT,
    KIND_CONNECTION_PUSH, KIND_EVENT, KIND_PRESENCE_EVICT, KIND_PRESENCE_PUT, KIND_PRESENCE_SYNC,
};

#[cfg(test)]
use kxed_presence::CONNECTION_OUTBOUND_CAPACITY;
use kxed_presence::{ClientFrame, PresenceRuntime};
use protocol::http::{
    bind as http_bind, health_router, reserved_path_guard, HttpState, MetricsRenderer,
};
use protocol::http_serve::serve as http_serve;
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
pub use kxed_macros::{dispatch, event, local, on};
#[doc(hidden)]
pub use kxed_resident::erased_resident;
pub use kxed_resident::{
    resident, DeactivateReason, OwnershipToken, PlacementMetricsSnapshot, PlacementWatch, Resident,
    ResidentCallError, ResidentCallRetry, ResidentCapability, ResidentCtx, ResidentError,
    ResidentFuture, ResidentId, ResidentIdError, ResidentIdentity, ResidentMetricsSnapshot,
    ResidentPlugin, ResidentRef, ResidentRegistrationError, ResidentService, ResidentSettings,
    ResidentSettingsError, IDLE_TIMEOUT_UNSET, MAX_RESIDENT_CALL_ATTEMPTS,
    MAX_RESIDENT_CALL_INITIAL_BACKOFF, MAX_RESIDENT_CALL_MAX_BACKOFF, MAX_RESIDENT_CALL_TIMEOUT,
    MAX_RESIDENT_CLAIM_CONCURRENCY, MAX_RESIDENT_CLAIM_GRACE, MAX_RESIDENT_DEACTIVATE_TIMEOUT,
    MAX_RESIDENT_IDLE_TIMEOUT, MAX_RESIDENT_ID_BUDGET, MAX_RESIDENT_ID_BYTES,
    MAX_RESIDENT_INSTANCES, MAX_RESIDENT_LEASE_TICK, MAX_RESIDENT_LEASE_TTL, MAX_RESIDENT_MAILBOX,
    MAX_RESIDENT_REDIRECTS, MAX_RESIDENT_RELEASE_TIMEOUT,
};
#[doc(hidden)]
pub use kxed_resident::{validate_residents, ResidentDecl};
pub use kxed_task::{
    task, CancelOutcome, ChildKey, ChildOutcomeOf, CronCancelOutcome, CronControlError, CronHandle,
    CronLookupError, CronOccurrence, CronOccurrenceCursor, CronOccurrenceId, CronReadError,
    CronSchedule, CronScheduleError, CronScheduleId, IdempotencyKey, InstanceTrigger, MapContext,
    MapEmitError, MapReduceTask, MapReport, MapTask, NormalTask, ReduceContext, ResultReadError,
    RetryPolicy, RetryableFailure, TaskAffinity, TaskContext, TaskControlError, TaskDeclaration,
    TaskFailure, TaskFuture, TaskHandle, TaskId, TaskLookupError, TaskMode, TaskOptions,
    TaskOptionsError, TaskOrigin, TaskOutcome, TaskRegistrationError, TaskRegistryError,
    TaskService, TaskServiceError, TaskSettings, TaskSpec, TaskStatus, TaskStatusError,
    TaskSubmitError, Tasks, MAX_AFFINITY_KEY_BYTES, MAX_AFFINITY_NAMESPACE_BYTES,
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
mod jobs;
mod mailbox;
mod map_reduce;
mod outbound;
mod outbound_datagram;
pub mod plugin;
pub mod plugins;
pub mod prelude;
mod protocol;
mod residents;
mod runtime;
mod serialization;
mod topic;

pub use api::{AppErr, JobCtx, Result};
pub use app::{App, Running};
pub use assembly::MAX_TCP_FRAME_LEN;
pub use connection::ConnCtx;
pub(crate) use connection::{
    create_connection, validate_binary_frame, ConnInner, ConnectionOwnerGuard,
    ConnectionTermination, ConnectionWire, TopicSink,
};
pub use context::{AppCtx, AppCtxExt};
pub(crate) use context::{HttpRequestBody, HttpRequestGuard};
pub(crate) use events::{
    broadcast_with_runtime, event_frame, event_json_category, event_json_reject,
    event_websocket_text, push_with_runtime, validated_websocket_text,
};
#[cfg(test)]
pub(crate) use events::{
    event_json_bytes, fanout_local, websocket_event_frame, UTF8_PROBE_CODEC, UTF8_PROBE_VALIDATIONS,
};
pub(crate) use jobs::check_kind_collision;
#[cfg(test)]
pub(crate) use mailbox::app_error_from_ask;
pub use mailbox::{
    dispatch_deadline, dispatch_error_from_reject, dispatch_local_until, dispatch_remote,
    dispatch_remote_until, dispatch_remote_until_detailed, dispatch_request_bytes, dispatch_route,
    DispatchCall, DispatchFut, DispatchReg, DispatchRemoteError, DispatchReply, DispatchRequest,
    DispatchRoute,
};
pub(crate) use mailbox::{render_dispatch_metrics, AppMailbox, HandlerSlot};
pub use map_reduce::{
    MapReduce, MapReduceCancel, MapReduceError, MapReduceRun, Mapper, MapperFuture,
    MAX_MAP_REDUCE_DEADLINE_LIMIT,
};
pub(crate) use outbound::{
    frame_send_reject, BytePermits, ClientFrameReceiver, ClientFrameSender, ConnectionFrame,
    QueuedClientFrame, CONNECTION_OUTBOUND_BYTE_CAPACITY, PROCESS_OUTBOUND_BYTE_CAPACITY,
};
pub(crate) use outbound_datagram::{
    DatagramReceiver, DatagramSender, QueuedDatagram, UdpFrameSink,
};
pub(crate) use protocol::{
    mount_ws_routes, spawn_tcp_accept, spawn_udp_expirer, spawn_udp_receive, spawn_udp_writer,
    track_http_requests,
};
#[cfg(test)]
pub(crate) use protocol::{new_connection, new_ws_connection};
pub use protocol::{
    Datagram, LengthPrefixTcpFramer, PluginRoutes, Router, Tcp, TcpFramer, UdpCtx, Ws, WsExt,
    WsFrame, MAX_TCP_PAYLOAD, MAX_UDP_PAYLOAD,
};
pub use residents::{resident, ResidentCtxExt};
pub(crate) use runtime::{
    active_runtime_weak, compose_runtime, install_active_runtime, reject_status,
    validate_task_concurrency, validate_udp_idle_timeout, ConnectionAdmission, ConnectionProtocol,
    FabricKernel, FabricState, HttpRequestAdmission, ReceiverRejectMetrics, Runtime,
    RuntimeComponents, RuntimeOwner, RuntimeSettings, RuntimeTask, TcpFn, UdpFn, WsHandler,
    WsRoute, APP_SLOT, UDP_BINDING_SHARDS, UDP_EXPIRY_BATCH, UDP_HANDLER_CAPACITY,
};
#[cfg(test)]
pub(crate) use runtime::{
    boot_runtime, TrackedChildTask, ACTIVE_RUNTIME, CONNECTION_CAPACITY, HTTP_OPERATIONS_CAPACITY,
};
pub(crate) use runtime::{wait_for_shutdown_signal, wait_for_watch, RuntimeConfigParts};
pub use runtime::{
    RuntimeConfig, MAX_HTTP_IN_FLIGHT_LIMIT, MAX_TASK_ADMISSION_TIMEOUT_LIMIT,
    MAX_TASK_CONCURRENCY_LIMIT, MAX_TASK_REMOTE_EXECUTE_TIMEOUT_LIMIT,
    MAX_TASK_SCHEDULED_CAPACITY_LIMIT, MAX_TASK_SCHEDULED_HORIZON_LIMIT,
    MAX_UDP_IDLE_TIMEOUT_LIMIT, MIN_TASK_CRON_RESUME_FENCE,
};
pub(crate) use serialization::postcard_bytes_with_limit;
#[doc(hidden)]
pub use serialization::{postcard_bytes, postcard_bytes_prefixed};
pub(crate) use topic::{TopicFanout, TopicSnapshot, TOPICS_PER_CONNECTION_CAPACITY};
#[cfg(test)]
pub(crate) use topic::{TOPIC_COPY_PROBE, TOPIC_COPY_PROBE_COPIES};

#[doc(hidden)]
pub use kxed_event::__inventory;
#[doc(hidden)]
pub use kxed_resident::__resident_kind_of;
#[doc(hidden)]
pub use kxed_task::__task_kind_of;
#[doc(hidden)]
pub use serde as __serde;

#[cfg(test)]
mod tests {
    use super::*;

    include!("tests/support.rs");
    include!("tests/runtime.rs");
    include!("tests/http_admission.rs");
    include!("tests/http_shutdown.rs");
    include!("tests/connections.rs");
    include!("tests/mailbox.rs");
    include!("tests/dispatch.rs");
    include!("tests/limits.rs");
    include!("tests/fanout_budget.rs");
    include!("tests/jobs.rs");
    include!("tests/events.rs");
    include!("tests/config.rs");
    include!("tests/config_residents.rs");
    include!("tests/config_task_storage.rs");
    include!("tests/config_livecell.rs");
    include!("tests/kernel.rs");
}
