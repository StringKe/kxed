mod api;
mod background_drain;
mod batch_loop;
mod capability;
mod context;
mod error;
mod graph;
mod health;
mod heartbeat;
mod lifecycle;
mod probe;
mod state;
mod status;
mod task_group;
mod tasks;
mod trace;

pub use crate::request::{HttpStage, PublicHttpGraphs, SealedHttpPipeline};
pub use api::{Plugin, PluginBundle, PluginDeclaration, PluginId, PluginResult};
pub use background_drain::{BackgroundBatchGuard, BackgroundDrain};
pub use batch_loop::{
    BatchLoop, BatchLoopControl, BatchLoopCtx, BatchLoopOptions, BatchLoopSchedule,
    IntoBatchLoopControl,
};
pub use capability::{CapabilityHint, PluginCapability, PluginCapabilityId};
pub use context::{PluginBuild, PluginRun, PluginStop};
pub use error::{PluginError, PluginPhase};
pub use graph::{CleanupBarrier, PluginRegistry};
pub use health::{
    HealthGate, HealthVerdict, PluginActivation, PluginHealth, PluginReadiness, PluginStatus,
};
pub use heartbeat::{
    emit_app_heartbeat, emit_heartbeat, resolve_heartbeat_service, HeartbeatLoop, HeartbeatOutcome,
    HEARTBEAT_LOG_TARGET,
};
pub use lifecycle::{PluginManager, PLUGIN_SHUTDOWN_DEADLINE};
pub(crate) use probe::RegisteredPlugins;
pub use probe::{ProcessLocalProbe, Published};
pub use state::AppState;
pub use status::{LifecyclePhase, PluginLifecycle};
pub use task_group::{PluginBlockingTask, PluginDetachable, PluginTaskAborted, PluginTasks};
#[cfg(any(test, feature = "testing"))]
#[cfg_attr(docsrs, doc(cfg(feature = "testing")))]
pub use tasks::PluginStopSignal;
pub use tasks::PluginStopToken;
