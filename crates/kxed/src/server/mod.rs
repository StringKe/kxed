mod admission;
#[cfg(test)]
mod boot;
mod compose;
mod config;
mod connection_count;
pub(crate) use config::TaskStorageBackend;
mod http_connections;
mod kernel;
mod lifecycle;
pub(crate) mod metrics;
mod operations;
mod placement;
mod public_config;
mod readiness;
mod request_id;
pub(crate) mod roster;
mod source_quota;
mod types;
mod udp;
mod version_skew;
pub(crate) mod wire_shapes;

#[cfg(test)]
pub(crate) use admission::HTTP_OPERATIONS_CAPACITY;
pub(crate) use admission::{
    ConnectionAdmission, ConnectionProtocol, ConnectionReject, HttpRequestAdmission,
};
#[cfg(test)]
pub(crate) use boot::{boot_runtime, boot_runtime_with};
pub(crate) use compose::{RuntimeComponents, RuntimeSettings, compose_runtime};
#[cfg(feature = "compression")]
pub(crate) use config::CompressionLevel;
#[cfg(feature = "static-files")]
pub(crate) use config::IMMUTABLE_MATCH;
pub(crate) use config::{
    CompressionSettings, H2Settings, HTTP_BODY_BUDGET_UNIT, HttpListenerConfig, HttpServeConfig,
    ListenerBinds, MAX_HTTP_TIMEOUT_LIMIT, ShutdownSignal, ShutdownSignals, StaticMount, StaticSpa,
    TlsKeyExchangePolicy, TlsSettings, TransportLimits, is_grpc, validate_listener_name,
    validate_task_concurrency, validate_task_settings, validate_udp_idle_timeout, wait_for_watch,
};
pub use config::{
    MAX_CONNECTION_LIMIT, MAX_HTTP_BODY_LIMIT, MAX_HTTP_IN_FLIGHT_LIMIT,
    MAX_TASK_ADMISSION_TIMEOUT_LIMIT, MAX_TASK_CONCURRENCY_LIMIT,
    MAX_TASK_REMOTE_EXECUTE_TIMEOUT_LIMIT, MAX_TASK_SCHEDULED_CAPACITY_LIMIT,
    MAX_TASK_SCHEDULED_HORIZON_LIMIT, MAX_UDP_BINDING_LIMIT, MAX_UDP_IDLE_TIMEOUT_LIMIT,
    MIN_TASK_CRON_RESUME_FENCE,
};
pub(crate) use http_connections::{
    HTTP_CONNECTION_BUFFER_BYTES, HttpConnectionLimit, HttpConnectionPermit, HttpListener,
    HttpTimeouts,
};
#[cfg(test)]
pub(crate) use http_connections::{HTTP_HEADER_READ_TIMEOUT, HttpConnectionDrain};
#[cfg(test)]
pub(crate) use kernel::FABRIC_SHUTDOWN_DEADLINE;
pub(crate) use kernel::{FabricKernel, FabricKernelOptions, FabricState, RuntimeOwner};
pub(crate) use metrics::build_info::MAX_APP_VERSION_BYTES;
pub(crate) use metrics::http_latency::UNMATCHED_ROUTE;
pub(crate) use public_config::{RuntimeConfig, RuntimeConfigParts};
#[cfg(test)]
pub(crate) use types::TrackedChildTask;
pub(crate) use types::{
    APP_SLOT, ReceiverRejectMetrics, Runtime, RuntimeTask, TcpFn, UDP_HANDLER_CAPACITY, UdpFn,
    WsRoute,
};
pub(crate) use udp::bindings::{UDP_BINDING_SHARDS, UDP_EXPIRY_BATCH};
pub(crate) use udp::drops::{UdpDropReason, UdpInboundStats};
