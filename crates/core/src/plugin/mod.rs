mod api;
mod capability;
mod cleanup;
mod context;
mod drop_guard;
mod error;
mod graph;
mod health;
mod lifecycle;
mod manager_api;
#[cfg(test)]
mod rollback_tests;
mod state;
mod status;
mod task_group;
mod tasks;
mod trace;

pub use crate::request::{HttpPipelineRegistry, HttpStage, PublicHttpGraphs, SealedHttpPipeline};
pub use api::{Plugin, PluginDependencies, PluginFuture, PluginId, PluginResult};
pub use capability::{PluginCapability, PluginCapabilityId};
pub use context::{PluginBuild, PluginDrain, PluginReady, PluginShutdown, PluginStart};
pub use error::{PluginError, PluginPhase};
pub use graph::{CleanupBarrier, PluginRegistry};
pub use health::{PluginActivation, PluginHealth, PluginReadiness, PluginStatus};
pub use lifecycle::PluginManager;
pub use state::AppState;
pub use status::{LifecyclePhase, PluginLifecycle};
pub use task_group::{PluginBlockingTask, PluginTasks};
#[doc(hidden)]
pub use tasks::PluginStopSignal;
pub use tasks::PluginStopToken;
