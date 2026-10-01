mod admission;
#[cfg(test)]
mod boot;
mod compose;
mod config;
pub(crate) use config::TaskStorageBackend;
mod http_connections;
mod kernel;
mod lifecycle;
pub(crate) mod metrics;
mod operations;
mod placement;
mod public_config;
mod types;
mod udp;

pub(crate) use admission::{ConnectionAdmission, ConnectionProtocol, HttpRequestAdmission};
#[cfg(test)]
pub(crate) use admission::{CONNECTION_CAPACITY, HTTP_OPERATIONS_CAPACITY};
#[cfg(test)]
pub(crate) use boot::boot_runtime;
pub(crate) use compose::{compose_runtime, RuntimeComponents, RuntimeSettings};
pub(crate) use config::{
    validate_task_concurrency, validate_task_settings, validate_udp_idle_timeout, wait_for_watch,
    ShutdownSignals,
};
pub use config::{
    MAX_HTTP_IN_FLIGHT_LIMIT, MAX_TASK_ADMISSION_TIMEOUT_LIMIT, MAX_TASK_CONCURRENCY_LIMIT,
    MAX_TASK_REMOTE_EXECUTE_TIMEOUT_LIMIT, MAX_TASK_SCHEDULED_CAPACITY_LIMIT,
    MAX_TASK_SCHEDULED_HORIZON_LIMIT, MAX_UDP_IDLE_TIMEOUT_LIMIT, MIN_TASK_CRON_RESUME_FENCE,
};
#[cfg(test)]
pub(crate) use http_connections::HTTP_HEADER_READ_TIMEOUT;
pub(crate) use http_connections::{
    HttpConnectionLimit, HttpConnectionPermit, HttpListener, HttpTimeouts,
    HTTP_CONNECTION_BUFFER_BYTES,
};
#[cfg(test)]
pub(crate) use kernel::FABRIC_SHUTDOWN_DEADLINE;
pub(crate) use kernel::{FabricKernel, FabricState, RuntimeOwner};
pub(crate) use lifecycle::{active_runtime_weak, install_active_runtime};
pub use public_config::RuntimeConfig;
pub(crate) use public_config::RuntimeConfigParts;
pub(crate) use types::{
    ReceiverRejectMetrics, Runtime, RuntimeTask, TcpFn, UdpFn, WsHandler, WsRoute, APP_SLOT,
    UDP_HANDLER_CAPACITY,
};
#[cfg(test)]
pub(crate) use types::{TrackedChildTask, ACTIVE_RUNTIME};
pub(crate) use udp::bindings::{UDP_BINDING_SHARDS, UDP_EXPIRY_BATCH};
pub(crate) use udp::drops::{UdpDropReason, UdpInboundStats};
