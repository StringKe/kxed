mod admission;
#[cfg(test)]
mod boot;
mod compose;
mod config;
mod kernel;
mod lifecycle;
pub(crate) mod metrics;
mod operations;
mod placement;
mod public_config;
#[path = "drop.rs"]
mod runtime_drop;
mod types;
mod udp;
mod udp_bindings;

pub(crate) use admission::{ConnectionAdmission, ConnectionProtocol, HttpRequestAdmission};
#[cfg(test)]
pub(crate) use admission::{CONNECTION_CAPACITY, HTTP_OPERATIONS_CAPACITY};
#[cfg(test)]
pub(crate) use boot::boot_runtime;
pub(crate) use compose::{compose_runtime, RuntimeComponents, RuntimeSettings};
#[cfg(all(test, feature = "livewire"))]
pub(crate) use config::livewire::SwitchMode;
#[cfg(feature = "livewire")]
pub(crate) use config::LivewireSection;
pub(crate) use config::{
    validate_task_concurrency, validate_udp_idle_timeout, wait_for_shutdown_signal, wait_for_watch,
};
pub use config::{
    MAX_HTTP_IN_FLIGHT_LIMIT, MAX_TASK_ADMISSION_TIMEOUT_LIMIT, MAX_TASK_CONCURRENCY_LIMIT,
    MAX_TASK_REMOTE_EXECUTE_TIMEOUT_LIMIT, MAX_TASK_SCHEDULED_CAPACITY_LIMIT,
    MAX_TASK_SCHEDULED_HORIZON_LIMIT, MAX_UDP_IDLE_TIMEOUT_LIMIT,
};
pub(crate) use kernel::{FabricKernel, FabricState, RuntimeOwner};
pub(crate) use lifecycle::{active_runtime_weak, install_active_runtime};
pub(crate) use operations::reject_status;
pub use public_config::RuntimeConfig;
pub(crate) use public_config::RuntimeConfigParts;
pub(crate) use types::{
    ReceiverRejectMetrics, Runtime, RuntimeTask, TcpFn, UdpFn, WsHandler, WsRoute, APP_SLOT,
    UDP_HANDLER_CAPACITY,
};
#[cfg(test)]
pub(crate) use types::{TrackedChildTask, ACTIVE_RUNTIME};
pub(crate) use udp_bindings::{UDP_BINDING_SHARDS, UDP_EXPIRY_BATCH};
